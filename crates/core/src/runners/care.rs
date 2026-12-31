//! Everyday care of a runner that is already set up: waiting for its job,
//! registering it again, cleaning its work folder, and the variables and
//! limits its jobs get.
use super::filter::proxy_variables;
use super::adopt::{REGISTRATION_FILES, read_plain, remove_registration};
use super::host::{Account, Host};
use super::ipc::{HelperRequest, call};
use super::change_user::forget_kept;
use super::lifecycle::start;
use super::settings::with_registration;
use super::paths::{file_name, join, unless_missing, within};
use super::record::*;
use super::request::{Request, ReviewItem, first_set, install_dir, service_name};
use super::service::{answered, job_state, recorded};
use super::setup::{JobRunning, apply_all, guard_job, install};
use super::toolchains::tool_cache;
use super::{Progress, native, note};
use crate::errors::join as join_errors;
use crate::{task, web};
use anyhow::{Context, Result, anyhow, bail};
use cap_std::fs::Dir;
use regex::Regex;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::sync::{Arc, LazyLock};
use tokio_util::sync::CancellationToken;

type Follower = Arc<dyn Fn(&Step) + Send + Sync>;

tokio::task_local! {
    static FOLLOW: Follower;
}

pub(super) const WAIT: &str = "wait";

/// Makes the operations in work wait until the runner's job has finished
/// instead of being refused. The helper waits, so the authorization is asked
/// for at once and not when the job ends. follow hears when waiting starts and
/// ends: only then can stopping leave a change half done.
pub fn when_idle<F: Future>(follow: impl Fn(&Step) + Send + Sync + 'static, work: F) -> impl Future<Output = F::Output> {
    FOLLOW.scope(Arc::new(follow), work)
}

/// The follower of when_idle, when this work runs inside it.
pub(super) fn waiting() -> Option<Follower> {
    FOLLOW.try_with(Clone::clone).ok()
}

/// The operations that can wait for a job. The others carry tokens that
/// expire after an hour, or never disturb a job.
pub(super) const WAITABLE: [&str; 8] = ["edit-user", "control", "repair", "update", "rollback", "reconfigure", "clean", "change-user"];

/// Returns once the runner runs no job.
pub(super) fn wait_idle(cancel: &CancellationToken, host: &dyn Host, name: &str, owner: i64, progress: Progress) -> Result<()> {
    let mut said = false;
    loop {
        let record = load_record(name)?; // read again: it may be changed or removed meanwhile
        record.check_owner(owner)?;
        let guarded = guard_job(host, &record, false, "this has to wait");
        if !guarded.as_ref().is_err_and(anyhow::Error::is::<JobRunning>) {
            if said {
                progress(Step { name: WAIT.into(), status: DONE.into(), detail: "The job has finished".into() });
            }
            return guarded;
        }
        if !said {
            note(progress, WAIT, "Waiting for the running job to finish");
            said = true;
        }
        task::pause(cancel, host.idle_poll()).map_err(|_| anyhow!("stopped waiting for the job; the runner was not changed"))?;
    }
}

/// Registers a runner again after GitHub dropped it: it deletes a runner that
/// stayed offline for long, an ephemeral one after its job, or one somebody
/// removed there. Files, user, access and settings stay.
pub fn reregister(cancel: &CancellationToken, host: &dyn Host, name: &str, token: &str, owner: i64, force: bool, progress: Progress) -> Result<Record> {
    if token.is_empty() {
        bail!("registering again needs a registration token or a connected account");
    }
    if let Ok(record) = load_record(name)
        && !record.installed
        && record.removal() == Removal::Never
    {
        return install(cancel, host, &record.request, token, owner, progress); // an earlier try stopped partway
    }
    register_with(cancel, host, name, None, token, owner, force, progress)
}

/// Registers a runner again, with the registration settings of want if given.
pub(super) fn register_with(
    cancel: &CancellationToken, host: &dyn Host, name: &str, want: Option<&Request>, token: &str, owner: i64, force: bool, progress: Progress,
) -> Result<Record> {
    let (mut record, account, _lock) = start(host, name, owner, force, "registering again restarts its service")?;
    let _host = lock_host(cancel)?;
    if want.is_none() {
        can_register(&record)?;
    }
    let service = service_name(name);
    let before = host.service_state(&service)?;
    let mut was = record.clone();
    host.remove_service(&service)?;
    let file = |name: &str| join(&install_dir(&was.request.name), name);
    let aside = REGISTRATION_FILES.map(|f| (file(f), file(&format!("{f}.old"))));
    // Kept until GitHub accepts the new registration: a mistyped token must not cost a working runner.
    let mut restore = || {
        let mut results: Vec<Result<()>> = aside.iter().map(|(live, old)| Ok(unless_missing(fs_err::rename(old, live))?)).collect();
        results.push(was.save());
        if before.installed {
            results.push(host.install_service(&was, &account));
            if !before.running {
                results.push(host.control_service(&service, "stop"));
            }
        }
        join_errors(results)
    };
    for (live, old) in &aside {
        if let Err(e) = unless_missing(fs_err::rename(live, old)) {
            return join_errors([Err(e.into()), restore()]).and(Ok(record));
        }
    }
    // Only its own registration is replaced: another place may have a runner of the same name.
    record.replace = want.is_none_or(|want| record.registered && want.target == record.request.target);
    if let Some(want) = want {
        record.request = with_registration(&record.request, want);
    }
    forget_kept(name)?; // one an interrupted change left would replace the new registration
    record.request.adopt.clear(); // its own registration from now on
    (record.registered, record.installed) = (false, false);
    for step in [REGISTER, SERVICE, VERIFY] {
        record.step(step).status = PENDING.into();
    }
    let result = record.save().and_then(|()| apply_all(cancel, host, &mut record, token, progress));
    match result {
        Err(e) if !record.registered => {
            remove_registration(name); // a half-made new one
            match restore() {
                Ok(()) => finished(was, Err(anyhow!("{e:#}. The runner is as it was before"))),
                Err(failed) => finished(record, join_errors([Err(e), Err(failed.context("putting the old registration back"))])),
            }
        }
        result => {
            for (_, old) in &aside {
                let _ = std::fs::remove_file(old);
            }
            finished(record, result)
        }
    }
}

fn can_register(record: &Record) -> Result<()> {
    if record.request.jit {
        bail!("a just-in-time runner registers for each job by itself");
    }
    record.request.target.supported()
}

/// Lists what reregister changes, without changing anything. It may block.
pub fn plan_register(name: &str) -> Result<Vec<ReviewItem>> {
    let record = load_record(name)?;
    can_register(&record)?;
    let url = record.request.target.url();
    Ok(vec![
        job_state(native::host(), &record),
        ReviewItem::new("Register", format!("{name} registers again with {url}; a runner GitHub still has under this name is replaced")),
        ReviewItem::new("Service", "Installed again and started"),
        ReviewItem::new("Kept", "Files, work folder, user, access and settings"),
    ])
}

/// Registers a runner of this computer again through the helper.
pub async fn register_host(cancel: &CancellationToken, name: &str, token: String, force: bool, progress: Progress<'_>) -> Result<Record> {
    recorded(call(cancel, HelperRequest { token, force, ..HelperRequest::new("register", name) }, progress).await?)
}

/// Deletes what jobs left in a runner's work folder: checkouts, downloaded
/// actions and temporary files. The tool cache stays, because the manager's
/// toolchains and setup-* actions use it. The next job starts fresh. freed
/// counts the deleted bytes, also when something failed.
pub fn clean(cancel: &CancellationToken, host: &dyn Host, name: &str, owner: i64, force: bool, freed: &mut u64, progress: Progress) -> Result<()> {
    let (record, account, _lock) = start(host, name, owner, force, "cleaning stops its service")?;
    let workspace = cleanable(&record)?;
    let service = service_name(name);
    let running = host.service_state(&service)?.running;
    if running {
        note(progress, "clean", "Stopping the runner service");
        host.control_service(&service, "stop")?;
    }
    let cleaned = delete_job_files(cancel, &workspace, &account, file_name(&tool_cache(&record)), freed, progress);
    let started = if running { host.control_service(&service, "start") } else { Ok(()) };
    join_errors([cleaned, started])
}

fn delete_job_files(cancel: &CancellationToken, workspace: &str, account: &Account, keep: &str, freed: &mut u64, progress: Progress) -> Result<()> {
    let root = open_workspace(workspace, account)?;
    note(progress, "clean", format!("Deleting job files in {workspace}"));
    let mut results = vec![];
    for entry in root.entries()? {
        if cancel.is_cancelled() {
            results.push(Err(anyhow!("stopped; the files deleted so far are gone")));
            break;
        }
        let entry = entry?;
        let name = entry.file_name();
        if name == keep {
            continue;
        }
        let folder = entry.file_type()?.is_dir();
        let size = if folder { entry.open_dir().map_or(0, |d| folder_size(&d)) } else { file_size(&entry) };
        let deleted = if folder { root.remove_dir_all(&name) } else { root.remove_file(&name).or_else(|e| root.remove_dir(&name).map_err(|_| e)) }; // Windows: a link to a folder
        match deleted {
            Ok(()) => *freed += size,
            Err(e) => results.push(Err(anyhow!("could not delete {}: {e}", join(workspace, &name.to_string_lossy())))),
        }
    }
    join_errors(results)
}

/// The work folder, if everything in it came from this runner's jobs.
pub(super) fn cleanable(record: &Record) -> Result<String> {
    let folder = |r: &Record| first_set(&r.workspace, &r.request.workspace_for()).to_owned();
    let workspace = folder(record);
    if !record.workspace_created {
        bail!("{workspace} existed before setup and may hold files that no job made; clean it by hand");
    }
    if cfg!(windows) && !record.request.workspace.is_empty() {
        // shortcut: a job could swap a folder outside the app's own for a link; lift this once its owner is checked there too.
        bail!("{workspace} is a folder of your choice; on Windows clean it by hand");
    }
    let shares = |r: &Record| {
        let other = folder(r);
        r.request.name != record.request.name && !r.removed() && (within(&other, &workspace) || within(&workspace, &other))
    };
    if let Some(other) = list_strict()?.iter().find(|r| shares(r)) {
        bail!("{workspace} is shared with the runner {}, which may be using it; clean it by hand", other.request.name);
    }
    Ok(workspace)
}

/// Opens a work folder to look or delete in it with administrator rights. The runner
/// user may be able to put a link in its place or above it, so everything goes
/// through one handle, on a folder that is that user's own.
pub(super) fn open_workspace(workspace: &str, account: &Account) -> Result<Dir> {
    let root = native::open_folder(workspace).ok().filter(|f| f.metadata().is_ok_and(|i| i.is_dir()) && native::own_folder(f, account));
    Ok(Dir::from_std_file(root.with_context(|| format!("{workspace} is not the work folder that setup created; nothing was changed"))?))
}

fn file_size(entry: &cap_std::fs::DirEntry) -> u64 {
    entry.metadata().ok().filter(cap_std::fs::Metadata::is_file).map_or(0, |i| i.len())
}

/// Only for a report, so it counts what can be read.
pub(super) fn folder_size(folder: &Dir) -> u64 {
    let entries = folder.entries().into_iter().flatten().flatten();
    entries
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => entry.open_dir().map_or(0, |d| folder_size(&d)),
            _ => file_size(&entry),
        })
        .sum()
}

/// Lists what clean changes, without changing anything. It may block.
pub fn plan_clean(name: &str) -> Result<Vec<ReviewItem>> {
    let record = load_record(name)?;
    let workspace = cleanable(&record)?;
    Ok(vec![
        job_state(native::host(), &record),
        ReviewItem::new("Deleted", format!("Checkouts, downloaded actions and temporary files in {workspace}")).risk("Files a job left there on purpose are deleted too"),
        ReviewItem::new("Kept", format!("The tool cache in {}, the registration and all settings", tool_cache(&record))),
        ReviewItem::new("Service", "Stopped while the files are deleted, then started again"),
    ])
}

/// Cleans a runner's work folder through the helper and says what it freed.
pub async fn clean_host(cancel: &CancellationToken, name: &str, force: bool, progress: Progress<'_>) -> Result<String> {
    let mut result = call(cancel, HelperRequest { force, ..HelperRequest::new("clean", name) }, progress).await?;
    if !result.error.is_empty() && !result.text.is_empty() {
        result.error += &format!(" ({})", result.text); // some files are gone all the same
    }
    answered(result)
}

pub(super) fn bytes_text(bytes: u64) -> String {
    let mib = bytes as f64 / f64::from(1 << 20);
    if mib >= 1024.0 { format!("{:.1} GiB", mib / 1024.0) } else { format!("{mib:.1} MiB") }
}

// Limits of the settings a runner's jobs get.
const MAX_VARIABLES: usize = 50;
const MAX_VALUE: usize = 4096;
/// The runner itself needs about 200 MB.
const MEMORY_MB: std::ops::RangeInclusive<i64> = 512..=64 << 20;
const CPU_PERCENT: std::ops::RangeInclusive<i64> = 10..=100 * 1024;

/// What is wrong with variables for jobs. The runner sets some names itself.
pub(super) fn env_problems(env: &BTreeMap<String, String>) -> Vec<String> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]{0,99}$").unwrap());
    let mut problems = vec![];
    if env.len() > MAX_VARIABLES {
        problems.push(format!("set at most {MAX_VARIABLES} variables"));
    }
    for (name, value) in env {
        let upper = name.to_uppercase();
        if !NAME.is_match(name) {
            problems.push(format!("variable {name:?}: use letters, digits and '_', not starting with a digit"));
        } else if upper == "PATH" || ["GITHUB_", "RUNNER_", "ACTIONS_RUNNER_INPUT_"].iter().any(|p| upper.starts_with(p)) {
            problems.push(format!("variable {name} is set by the runner itself"));
        } else if value.len() > MAX_VALUE || value.contains(|c: char| c < ' ' || c == '\x7f') {
            problems.push(format!("variable {name}: use at most {MAX_VALUE} characters on one line"));
        }
    }
    problems
}

pub(super) fn limit_problems(cpu_percent: i64, memory_mb: i64) -> Vec<String> {
    let mut problems = vec![];
    if cpu_percent != 0 && !CPU_PERCENT.contains(&cpu_percent) {
        problems.push("processor limit: use 0.1 or more processors".into());
    }
    if memory_mb != 0 && !MEMORY_MB.contains(&memory_mb) {
        problems.push(format!("memory limit: use {} MB or more", MEMORY_MB.start()));
    }
    problems
}

/// Refuses limits the operating system can't hold a runner to.
pub(super) fn limits_supported(os: &str, request: &Request) -> Result<()> {
    if os == "darwin" && request.is_limited() {
        bail!("processor and memory limits need Linux or Windows; macOS has none for a service as a whole");
    }
    if os != "linux" && request.sites().is_some() {
        bail!("limiting a runner to chosen websites is available on Linux only");
    }
    Ok(())
}

pub(super) fn limits_text(request: &Request, os: &str) -> String {
    let mut parts = vec![];
    if request.cpu_percent != 0 {
        parts.push(format!("{} processors", request.cpu_percent as f64 / 100.0));
    }
    if request.memory_mb != 0 {
        parts.push(format!("{} GiB of memory", request.memory_mb as f64 / 1024.0));
    }
    let (parts, windows) = (parts.join(" and "), os == "windows");
    let whom = if request.rootless() { "the runner, its jobs and their containers together" } else { "the runner and its jobs" };
    let more = if windows { "gets an error" } else { "is ended" };
    let text = format!("At most {parts} for {whom}. A job that needs more memory {more}");
    if request.docker && request.docker_rootful { text + ". Containers of the computer's own Docker run outside the service and are not limited" } else { text }
}

pub(super) const ENV_FILE: &str = ".env";

/// Puts the runner's variables into its .env file, which the runner reads when
/// it starts and passes on to jobs. Lines it did not write stay.
pub(super) fn write_env(record: &mut Record, account: &Account) -> Result<()> {
    let mut env = record.request.env.clone();
    if record.request.sites().is_some() {
        env.extend(proxy_variables());
    }
    if env.is_empty() && record.env_set.is_empty() {
        return Ok(());
    }
    let path = join(&install_dir(&record.request.name), ENV_FILE);
    let data = match read_plain(&path, 1 << 20) {
        Err(e) if is_missing(&e) => vec![],
        read => read?,
    };
    let own = |line: &str| {
        let name = line.split('=').next().unwrap_or("");
        env.contains_key(name) || record.env_set.iter().any(|n| n == name)
    };
    let text = String::from_utf8_lossy(&data);
    let kept = text.lines().filter(|l| !l.is_empty() && !own(l)).map(str::to_owned);
    let end = if cfg!(windows) { "\r\n" } else { "\n" };
    let lines: String = kept.chain(env.iter().map(|(k, v)| format!("{k}={v}"))).map(|l| l + end).collect();
    // Written beside it and moved: never through a link the runner user left.
    let new = format!("{path}.new");
    let _ = std::fs::remove_file(&new);
    let written = private_file(&new).and_then(|mut file| {
        file.write_all(lines.as_bytes())?;
        native::give_file(&file, &new, account)
    });
    written.and_then(|()| Ok(fs_err::rename(&new, &path)?)).inspect_err(|_| _ = std::fs::remove_file(&new))?;
    record.env_set = env.keys().cloned().collect();
    Ok(())
}

/// Makes a file that did not exist, readable only by its owner.
pub(super) fn private_file(path: &str) -> Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).with_context(|| format!("could not write {path}"))
}

/// Lets this process download through the proxy the runner was given.
pub(super) fn use_proxy(request: &Request) {
    let setting = |name: &str| request.env.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
    web::use_proxy(web::Proxies { http: setting("HTTP_PROXY"), https: setting("HTTPS_PROXY"), except: setting("NO_PROXY") });
}
