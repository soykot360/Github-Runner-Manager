//! What the runner tests share: a manager folder per test and a computer that
//! only pretends to change.
#![cfg_attr(windows, allow(dead_code))] // most of it serves the Unix tests
use super::host::{Account, AclSnapshot, DockerInfo, Host, ServiceState};
use super::jit::JitApi;
use super::process::Failed;
use super::record::{Incomplete, Isolation, Record, RootlessState, Step};
use super::request::{Request, default_user, default_user_on, first_set};
use super::setup::{RemoveOptions, install, remove};
use super::target::parse_target;
use crate::runnerpkg::Asset;
use crate::toolchain::{Artifact, Tool};
use anyhow::{Result, anyhow, bail};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[cfg(unix)]
mod care;
#[cfg(unix)]
mod change_user;
#[cfg(target_os = "linux")]
mod linux;
mod plain;
#[cfg(unix)]
mod rename;
#[cfg(unix)]
mod settings;
#[cfg(unix)]
mod setup;
#[cfg(unix)]
mod share;
#[cfg(unix)]
mod state;
#[cfg(unix)]
mod sync;
#[cfg(unix)]
mod tools;
#[cfg(windows)]
mod windows;

thread_local! {
    /// The manager's folder of the test on this thread.
    pub(super) static BASE: RefCell<Option<String>> = const { RefCell::new(None) };
    static FOLDER: RefCell<Option<tempfile::TempDir>> = const { RefCell::new(None) };
}

const TOKEN: &str = "AAAAABBBBBCCCCCDDDDDEEEEEFFFF";

type Snapshot = Arc<dyn Fn(&str) -> AclSnapshot + Send + Sync>;
type StageHook = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
struct State {
    /// Every run_as command line.
    ran: Vec<String>,
    /// The arguments of the last one.
    args: Vec<String>,
    users: BTreeMap<String, Account>,
    created: usize,
    docker_adds: usize,
    docker_users: BTreeSet<String>,
    snapshots: usize,
    grants: BTreeMap<String, String>,
    restored: BTreeMap<String, AclSnapshot>,
    logins: Vec<String>,
    outbound: Vec<i64>,
    limits: BTreeMap<i64, (i64, i64)>,
    rootless: BTreeSet<String>,
    /// The variables and arguments of each config.sh run.
    registered: Vec<String>,
    released: Vec<String>,
    maintenance: Option<Vec<String>>,
    service: ServiceState,
    /// A service that runs whatever happens to the others.
    runs: &'static str,
    // What goes wrong.
    fail_grant: bool,
    fail_token: bool,
    delete_error: Option<&'static str>,
    busy: bool,
    busy_error: Option<&'static str>,
    /// Reports a job this many more times.
    busy_left: usize,
    busy_calls: usize,
    snapshot: Option<Snapshot>,
    stage_hook: Option<StageHook>,
    share: bool,
    newest_go: &'static str,
}

/// Records what it is asked to change instead of changing it.
#[derive(Default)]
struct Fake {
    state: Mutex<State>,
    jit: Option<Arc<dyn Fn() -> Box<dyn JitApi> + Send + Sync>>,
}

impl Fake {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

impl Host for Fake {
    fn os(&self) -> &'static str {
        "linux"
    }
    fn lookup_user(&self, name: &str) -> Result<Option<Account>> {
        Ok(self.state().users.get(name).cloned())
    }
    fn create_user(&self, name: &str, home: &str) -> Result<Account> {
        let account = Account { home: home.into(), ..own_account(name) };
        let mut state = self.state();
        state.created += 1;
        state.users.insert(name.into(), account.clone());
        Ok(account)
    }
    fn delete_user(&self, account: &Account) -> Result<()> {
        let mut state = self.state();
        if let Some(error) = state.delete_error {
            bail!(error);
        }
        state.users.remove(&account.name);
        Ok(())
    }
    fn user_problems(&self, _: &CancellationToken, _: &Account) -> Vec<String> {
        vec![]
    }
    fn snapshot_acl(&self, path: &str, _: &Account, _: bool) -> Result<AclSnapshot> {
        let mut state = self.state();
        state.snapshots += 1;
        Ok(state.snapshot.as_ref().map(|s| s(path)).unwrap_or_default())
    }
    fn grant(&self, path: &str, _: &Account, access: &str, _: &AclSnapshot) -> Result<()> {
        let mut state = self.state();
        if state.fail_grant {
            bail!("setfacl failed partway");
        }
        state.grants.insert(path.into(), access.into());
        Ok(())
    }
    fn restore_acl(&self, path: &str, _: &Account, prior: &AclSnapshot) -> Result<()> {
        let mut state = self.state();
        state.grants.remove(path);
        state.restored.insert(path.into(), prior.clone());
        Ok(())
    }
    fn can_access(&self, _: &CancellationToken, _: &Account, path: &str, mode: &str) -> bool {
        match mode {
            "traverse" => !path.ends_with("locked"),
            "read" => !std::env::var("HOME").is_ok_and(|home| path.starts_with(&home)) || self.state().grants.contains_key(path),
            _ => true,
        }
    }
    fn docker(&self) -> DockerInfo {
        DockerInfo { supported: true, mode: "rootful".into(), grant: "docker group".into(), ..DockerInfo::default() }
    }
    fn docker_group(&self, account: &Account, add: bool) -> Result<bool> {
        let mut state = self.state();
        state.docker_adds += usize::from(add);
        Ok(if add { state.docker_users.insert(account.name.clone()) } else { state.docker_users.remove(&account.name) })
    }
    fn enable_rootless(&self, _: &CancellationToken, account: &Account, done: &mut RootlessState) -> Result<()> {
        let mut state = self.state();
        state.docker_adds += 1;
        if state.rootless.insert(account.name.clone()) {
            *done = RootlessState { subids: "100000-165535".into(), linger: true };
        }
        Ok(())
    }
    fn disable_rootless(&self, _: &CancellationToken, account: &Account, _: &RootlessState) -> Result<()> {
        self.state().rootless.remove(&account.name);
        Ok(())
    }
    fn restrict_logins(&self, _: &CancellationToken, users: &[String]) -> Result<()> {
        self.state().logins = users.to_vec();
        Ok(())
    }
    fn restrict_outbound(&self, _: &CancellationToken, users: &BTreeMap<i64, Option<Vec<String>>>, _: &[String]) -> Result<()> {
        self.state().outbound = users.keys().copied().collect();
        Ok(())
    }
    fn limit_users(&self, _: &CancellationToken, limits: &BTreeMap<i64, (i64, i64)>) -> Result<()> {
        self.state().limits = limits.clone();
        Ok(())
    }
    fn controls(&self, _: &CancellationToken, _: &Record, _: &Account) -> Vec<Isolation> {
        vec![Isolation { name: "Interactive login".into(), available: true, enforced: true, detail: String::new() }]
    }
    fn missing_dependencies(&self, _: Option<&Request>) -> Result<Vec<String>> {
        Ok(vec![])
    }
    fn install_dependencies(&self, _: &CancellationToken, _: &[String]) -> Result<()> {
        Ok(())
    }
    fn stage(&self, _: &CancellationToken, dir: &str, _: &Asset) -> Result<()> {
        std::fs::create_dir_all(format!("{dir}/bin"))?;
        let hook = self.state().stage_hook.clone();
        if let Some(hook) = hook {
            hook(dir);
        }
        Ok(std::fs::write(format!("{dir}/config.sh"), "#!/bin/sh\n")?)
    }
    fn run_as(&self, _: &CancellationToken, _: &Account, _: &str, env: &[String], program: &str, args: &[&str]) -> Result<String, Failed> {
        let mut state = self.state();
        state.ran.push(format!("{program} {}", args.join(" ")));
        state.args = args.iter().map(|a| (*a).to_owned()).collect();
        if program == "./config.sh" {
            let words: Vec<_> = env.iter().map(String::as_str).chain(args.iter().copied()).collect();
            state.registered.push(words.join(" "));
            if state.fail_token {
                let token = env[0].trim_start_matches("ACTIONS_RUNNER_INPUT_TOKEN=");
                return Err(Failed::status(format!("Http response code: NotFound from 'POST https://api.github.com/actions/runner-registration' {token}"), 1));
            }
        }
        Ok(String::new())
    }
    fn schedule_maintenance(&self, command: Option<&[String]>) -> Result<()> {
        self.state().maintenance = command.map(<[String]>::to_vec);
        Ok(())
    }
    fn idle_time(&self, _: u32) -> Duration {
        Duration::ZERO
    }
    fn install_service(&self, record: &Record, _: &Account) -> Result<()> {
        self.state().service = ServiceState { installed: true, running: true, start_at_boot: record.request.start_at_boot, ..ServiceState::default() };
        Ok(())
    }
    fn remove_service(&self, _: &str) -> Result<()> {
        self.state().service = ServiceState::default();
        Ok(())
    }
    fn control_service(&self, _: &str, action: &str) -> Result<()> {
        let service = &mut self.state().service;
        match action {
            "enable" | "disable" => service.start_at_boot = action == "enable",
            _ => service.running = action != "stop",
        }
        Ok(())
    }
    fn service_state(&self, name: &str) -> Result<ServiceState> {
        let state = self.state();
        Ok(ServiceState { running: state.service.running || !state.runs.is_empty() && name.ends_with(state.runs), ..state.service.clone() })
    }
    fn busy(&self, _: &Record, _: &Account) -> Result<bool> {
        let mut state = self.state();
        state.busy_calls += 1;
        if let Some(error) = state.busy_error {
            bail!(error);
        }
        let more = state.busy_left > 0;
        state.busy_left = state.busy_left.saturating_sub(1);
        Ok(state.busy || more)
    }
    fn logs(&self, _: &Record, _: usize) -> Result<String> {
        Ok("token AABBCCDDEEFFGGHHIIJJKKLLMMNNO in log".into())
    }
    fn release_rights(&self, account: &Account) -> Result<()> {
        self.state().released.push(account.name.clone());
        Ok(())
    }
    fn shares_packages(&self) -> bool {
        self.state().share
    }
    fn release(&self, _: &CancellationToken, version: &str) -> Result<Asset> {
        Ok(Asset { version: first_set(version, crate::runnerpkg::VERSION).into(), name: String::new(), size: 0, sha256: [0; 32] })
    }
    fn resolve_tool(&self, _: &CancellationToken, tool: Tool, spec: &str) -> Result<Artifact> {
        let version = if spec == "1.1.0" { spec.into() } else { format!("1.{}.0", self.state().newest_go) };
        Ok(Artifact {
            tool: tool.name().into(),
            version,
            arch: "x64".into(),
            url: "https://go.dev/dl/x".into(),
            sha256: "a".repeat(64),
            format: "tar.gz".into(),
            strip: 1,
            ..Artifact::default()
        })
    }
    fn fetch_tool(&self, _: &CancellationToken, artifact: &Artifact, dir: &Path) -> Result<PathBuf> {
        let path = dir.join("a.tar.gz");
        let file = std::fs::File::create(&path)?;
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(file, flate2::Compression::fast()));
        let body = format!("#!/bin/sh\necho go{}", artifact.version);
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o755);
        header.set_size(body.len() as u64);
        tar.append_data(&mut header, "go/bin/go", body.as_bytes())?;
        tar.into_inner()?.finish()?;
        Ok(path)
    }
    fn jit_api(&self, _: &str, _: &str) -> Result<Box<dyn JitApi>> {
        Ok(self.jit.as_ref().unwrap()())
    }
    fn idle_poll(&self) -> Duration {
        Duration::from_millis(1)
    }
    fn jit_poll(&self) -> Duration {
        Duration::from_millis(1)
    }
}

/// An account with the IDs of the person running the tests.
fn own_account(name: &str) -> Account {
    #[cfg(unix)]
    let (uid, gid) = (me(), nix::unistd::Gid::current().as_raw().into());
    #[cfg(windows)]
    let (uid, gid) = (0, 0);
    Account { name: name.into(), uid, gid, ..Account::default() }
}

#[cfg(unix)]
fn me() -> i64 {
    nix::unistd::Uid::current().as_raw().into()
}

fn quiet(_: Step) {}

fn go() -> CancellationToken {
    CancellationToken::new()
}

fn cancelled() -> CancellationToken {
    let cancel = CancellationToken::new();
    cancel.cancel();
    cancel
}

fn valid() -> Request {
    Request {
        target: parse_target("https://github.com/octo/app").unwrap(),
        name: "build-01".into(),
        labels: vec!["gpu".into()],
        user: "ghr-build-01".into(),
        create_user: true,
        start_at_boot: true,
        ..Request::default()
    }
}

/// Gives this test a manager folder of its own.
fn setup_base() -> Request {
    let folder = tempfile::tempdir().unwrap();
    let path = super::paths::resolve(folder.path().to_str().unwrap()).unwrap();
    BASE.set(Some(path));
    FOLDER.set(Some(folder));
    Request { docker: true, ..valid() }
}

/// A folder that goes with the test's own.
fn scratch(name: &str) -> String {
    let folder = FOLDER.with_borrow(|f| f.as_ref().unwrap().path().join("scratch").join(name));
    std::fs::create_dir_all(&folder).unwrap();
    folder.to_str().unwrap().to_owned()
}

fn add(host: &Fake, request: &Request) -> Result<Record> {
    install(&go(), host, request, TOKEN, 0, &quiet)
}

/// A computer with one runner of root.
fn installed(name: &str) -> (Fake, Request) {
    let request = Request { name: name.into(), user: default_user(name), ..setup_base() };
    let host = Fake::default();
    add(&host, &request).unwrap();
    (host, request)
}

fn delete(host: &Fake, name: &str, options: &RemoveOptions) -> Result<Record> {
    remove(&go(), host, name, options, 0, &quiet)
}

/// Removes everything setup made, and nothing on GitHub.
fn everything() -> RemoveOptions {
    RemoveOptions { delete_user: true, delete_workspace: true, ..RemoveOptions::default() }
}

/// The error text of a result that must have failed with want in it.
#[track_caller]
fn refused<T>(result: Result<T>, want: &str) -> anyhow::Error {
    let error = result.err().unwrap_or_else(|| anyhow!("no error"));
    assert!(format!("{error:#}").contains(want), "{error:#}; want {want:?}");
    error
}

/// The record an unfinished operation left, after the same check.
#[track_caller]
fn unfinished(result: Result<Record>, want: &str) -> Record {
    *refused(result, want).downcast::<Incomplete>().unwrap().record
}

fn exists(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn put(path: &str, text: &str) {
    std::fs::create_dir_all(Path::new(path).parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}
