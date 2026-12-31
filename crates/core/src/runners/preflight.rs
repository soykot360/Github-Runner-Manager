use super::host::Host;
use super::paths::{dir, exists};
use super::request::{Request, base};
use super::service::Status;
use super::native;
use anyhow::{Result, bail};
use futures_util::future::join_all;
use jiff::Timestamp;
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::time::Duration;

/// One preflight or health finding.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

impl Check {
    fn new(name: impl Into<String>, ok: bool, detail: impl Into<String>) -> Check {
        Check { name: name.into(), ok, detail: detail.into() }
    }
}

const GIB: f64 = (1u64 << 30) as f64;
const MIN_FREE: u64 = 10 << 30; // runner files, work folder and a few toolchains
const LOW_FREE: u64 = 5 << 30;
const LOW_FREE_FACTOR: f64 = 0.10;

/// The hosts a runner talks to, per GitHub's self-hosted runner communication
/// requirements.
const GITHUB_HOSTS: [&str; 9] = [
    "github.com",
    "api.github.com",
    "codeload.github.com",
    "pipelines.actions.githubusercontent.com",
    "results-receiver.actions.githubusercontent.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "pkg.actions.githubusercontent.com",
    "ghcr.io",
];

/// Opens a verified TLS connection to host, and nothing more.
async fn dial(host: &str) -> Result<()> {
    let client = reqwest::Client::builder().https_only(true).no_proxy().redirect(Policy::none()).connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(12)).build()?;
    match client.head(format!("https://{host}/")).send().await {
        Err(e) if e.is_connect() || e.is_timeout() => {
            let mut cause: &dyn std::error::Error = &e;
            while let Some(next) = cause.source() {
                cause = next;
            }
            bail!("{cause}")
        }
        _ => Ok(()), // whatever it answered, the connection was made
    }
}

/// Checks this computer before a runner is set up: disk space for the runner
/// and its workspace, a workspace mount that allows programs to run, HTTPS to
/// every GitHub host the runner needs, and dependencies.
pub async fn preflight(request: &Request) -> Vec<Check> {
    let dials = join_all(GITHUB_HOSTS.map(dial));
    let own = request.clone();
    let local = tokio::task::spawn_blocking(move || (disk_checks(&own), dependency_check(native::host(), &own)));
    let (dials, local) = tokio::join!(dials, local);
    let Ok((mut checks, dependencies)) = local else {
        return vec![Check::new("Preflight", false, "the checks stopped unexpectedly; try again")];
    };
    checks.extend(GITHUB_HOSTS.iter().zip(dials).map(|(host, reached)| match reached {
        Ok(()) => Check::new(format!("GitHub {host}"), true, "HTTPS reachable"),
        Err(e) => Check::new(format!("GitHub {host}"), false, format!("not reachable over HTTPS: {e:#}")),
    }));
    checks.push(dependencies);
    checks
}

pub(super) fn disk_checks(request: &Request) -> Vec<Check> {
    let mut checks = vec![];
    let workspace = existing_parent(&request.workspace_for());
    for (label, path) in [("Runner files", &existing_parent(&base())), ("Workspace", &workspace)] {
        checks.push(match native::disk_space(path) {
            Ok((free, total)) => Check::new(format!("{label} disk"), free >= MIN_FREE, format!("{} free of {} at {path} (10 GiB recommended)", gib(free), gib(total))),
            Err(e) => Check::new(format!("{label} disk"), false, format!("{e:#}")),
        });
    }
    let options = native::mount_options(&workspace);
    if options.split(',').any(|o| o == "noexec") {
        checks.push(Check::new("Workspace mount", false, format!("{workspace} is mounted noexec; jobs could not run their tools there")));
    } else if !options.is_empty() {
        checks.push(Check::new("Workspace mount", true, format!("mounted {options}")));
    }
    checks
}

pub(super) fn dependency_check(host: &dyn Host, request: &Request) -> Check {
    match host.missing_dependencies(Some(request)) {
        Err(e) => Check::new("Dependencies", false, format!("{e:#}")),
        Ok(missing) if missing.is_empty() => Check::new("Dependencies", true, "all present"),
        Ok(missing) => Check::new("Dependencies", false, format!("setup installs: {}", missing.join(", "))),
    }
}

pub(super) fn existing_parent(path: &str) -> String {
    let mut path = path.to_owned();
    while !exists(&path) && dir(&path) != path {
        path = dir(&path);
    }
    path
}

fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / GIB)
}

/// The state of this computer and its runners.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Health {
    pub time: Timestamp,
    pub memory: Memory,
    /// -1 where the system does not report it.
    pub load_1m: f64,
    pub cpus: usize,
    pub disks: Vec<Disk>,
    pub runners: Vec<Status>,
    pub alerts: Vec<Check>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub total_bytes: u64,
    pub available_bytes: u64,
    /// Why the totals are unknown; both are then 0.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub unavailable: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Disk {
    pub path: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
}

/// Gathers health and raises alerts: stopped services, low disk, low memory, a
/// runner GitHub reports offline (when the rows carry GitHub state).
pub fn host_health(runners: Vec<Status>) -> Health {
    health_with(runners, native::memory())
}

pub(super) fn health_with(runners: Vec<Status>, memory: Result<(u64, u64)>) -> Health {
    let mut alerts = vec![];
    let memory = match memory {
        Err(e) => Memory { unavailable: format!("the system did not report memory: {e:#}"), ..Memory::default() },
        Ok((total, available)) if total == 0 || available > total => {
            Memory { unavailable: format!("the system reported {available} bytes available of {total}"), ..Memory::default() }
        }
        Ok((total_bytes, available_bytes)) => Memory { total_bytes, available_bytes, unavailable: String::new() },
    };
    let (mut disks, mut seen) = (vec![], HashSet::new());
    let workspaces = runners.iter().map(|s| s.record.request.workspace_for());
    for path in [base()].into_iter().chain(workspaces) {
        let path = existing_parent(&path);
        let Ok((free_bytes, total_bytes)) = native::disk_space(&path) else { continue };
        if !seen.insert((free_bytes, total_bytes)) {
            continue;
        }
        if free_bytes < LOW_FREE || (free_bytes as f64) < LOW_FREE_FACTOR * total_bytes as f64 {
            alerts.push(Check::new("Low disk", false, format!("{} free at {path}", gib(free_bytes))));
        }
        disks.push(Disk { path, free_bytes, total_bytes });
    }
    if memory.unavailable.is_empty() && (memory.available_bytes as f64) < 0.05 * memory.total_bytes as f64 {
        alerts.push(Check::new("Low memory", false, format!("{} available of {}", gib(memory.available_bytes), gib(memory.total_bytes))));
    }
    for row in &runners {
        let request = &row.record.request;
        let name = &request.name;
        if row.record.installed && !request.jit && !row.service.running {
            alerts.push(Check::new("Service stopped", false, format!("{name} is not running")));
        } else if !request.jit && row.github.as_ref().is_some_and(|g| g.status == "offline") {
            alerts.push(Check::new("Offline on GitHub", false, format!("{name} is running here but GitHub reports it offline")));
        }
        if !row.problem.is_empty() {
            alerts.push(Check::new("Problem", false, format!("{name}: {}", row.problem)));
        }
    }
    if let Ok(schedule) = super::maintenance::backup_schedule()
        && !schedule.error.is_empty()
    {
        alerts.push(Check::new("Backup failed", false, schedule.error));
    }
    let cpus = std::thread::available_parallelism().map_or(1, usize::from);
    Health { time: Timestamp::now(), memory, load_1m: native::load_average(), cpus, disks, runners, alerts }
}

