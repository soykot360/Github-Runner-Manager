//! What the Desktop window can ask for, on this computer and, over SSH, on
//! others. The command line answers the requests of other computers too.
mod accounts;
mod computers;
mod install;
mod runners;
mod serve;
mod ssh_config;
#[cfg(test)]
mod tests;
mod updates;
mod watch;

use anyhow::{Result, anyhow, bail};
use ghrunner_core::accounts::DeviceSession;
use ghrunner_core::platform::VERSION;
use ghrunner_core::runners::{Step, when_idle};
use ghrunner_core::{json, task};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

pub use serve::serve_remote;
pub use watch::watch;

/// The program around the backend: the Desktop's window, or the connection to
/// another computer, which can only follow the progress.
pub trait Shell: Send + Sync {
    /// Takes the progress of a runner operation: {runner, step}.
    fn progress(&self, event: Value);

    /// Lets the person pick a file or folder; None when they cancel. It may block.
    fn choose(&self, _: Choice) -> Result<Option<PathBuf>> {
        bail!("choosing files is not available here")
    }

    /// Whether the app opens when the person signs in. It may block.
    fn at_login(&self) -> Result<bool> {
        Ok(false)
    }

    fn set_at_login(&self, _: bool) -> Result<()> {
        bail!("start at login is not available here")
    }
}

/// What the backend needs from the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Open(Backup),
    Save(Backup),
    AppKey,
    DownloadFolder,
    Package,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backup {
    Profiles,
    RunnerState,
}

type Args = Vec<Value>;
type Answer<'a> = Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>>;

pub struct Backend {
    shell: Arc<dyn Shell>,
    /// A browser sign-in that waits for the person.
    device: Mutex<Option<DeviceSession>>,
    /// A GitHub App private key the person chose. Only the name of its file
    /// reaches the window; the key stays here until the App is saved.
    app_key: Mutex<Option<Zeroizing<Vec<u8>>>>,
    /// Runners a person stopped from this window.
    stopped: Mutex<HashSet<String>>,
    ssh: Box<dyn Fn(&str, &str) -> Command + Send + Sync>,
}

impl Backend {
    pub fn new(shell: Arc<dyn Shell>) -> Backend {
        Backend { shell, device: Mutex::default(), app_key: Mutex::default(), stopped: Mutex::default(), ssh: Box::new(computers::ssh) }
    }

    /// Answers one call of the window. Cancelling a change stops it before its
    /// next step; running it again resumes it.
    pub fn call<'a>(&'a self, cancel: &'a CancellationToken, method: &'a str, args: Vec<Value>) -> Answer<'a> {
        Box::pin(async move {
            // These see to it themselves that nothing is left half done.
            let changes = ["OnComputer", "WhenIdle", "InstallUpdate", "AddRunner", "RemoveRunner", "RenameRunner", "RegisterRunner", "ReconfigureRunner", "RunnerState"];
            if changes.contains(&method) || SHARED.contains(&method) {
                return self.change(cancel, method, args).await;
            }
            task::until(cancel, self.window(method, args)).await
        })
    }

    async fn change(&self, cancel: &CancellationToken, method: &str, args: Args) -> Result<Value> {
        match method {
            "OnComputer" => {
                let (computer, method, args): (String, String, Args) = decode(args)?;
                self.on_computer(cancel, &computer, None, &method, args).await
            }
            "WhenIdle" => {
                let (id, method, args): (String, String, Args) = decode(args)?;
                if !["ControlRunner", "RepairRunner", "UpdateRunner", "BulkRunners", "ReconfigureRunner", "CleanRunner", "ChangeRunnerUser"].contains(&method.as_str()) {
                    bail!("this cannot wait for a running job");
                }
                when_idle(self.follow(&id), self.call(cancel, &method, args)).await
            }
            "InstallUpdate" => {
                let (version, source, digest): (String, String, String) = decode(args)?;
                reply(updates::install(cancel, "desktop", &updates::channel().await?, &version, &source, &digest).await?)
            }
            "AddRunner" => {
                let (request, account, token): (_, String, String) = decode(args)?;
                reply(self.add_runner(cancel, request, &account, token).await?)
            }
            "RemoveRunner" => {
                let (name, options, account, token): (String, _, String, String) = decode(args)?;
                reply(self.remove_runner(cancel, &name, options, &account, token).await?)
            }
            "RenameRunner" => {
                let (name, to, account, registration, removal, force): (String, String, String, String, String, bool) = decode(args)?;
                reply(self.rename_runner(cancel, &name, &to, &account, registration, removal, force).await?)
            }
            "RegisterRunner" => {
                let (name, account, token, force): (String, String, String, bool) = decode(args)?;
                reply(self.register_runner(cancel, &name, &account, token, force).await?)
            }
            "ReconfigureRunner" => {
                let (want, account, force) = decode(args)?;
                reply(self.reconfigure_runner(cancel, want, account, force).await?)
            }
            "RunnerState" => {
                let (passphrase, restore): (Zeroizing<String>, bool) = decode(args)?;
                self.runner_state(None, cancel, passphrase, restore).await
            }
            _ => self.shared(cancel, method, args).await,
        }
    }

    async fn window(&self, method: &str, args: Args) -> Result<Value> {
        match method {
            "ProfileBackup" => {
                let (passphrase, restore) = decode(args)?;
                self.profile_backup(passphrase, restore).await
            }
            "Accounts" => {
                none(args)?;
                accounts::with(async |p| reply(p.list()?)).await
            }
            "AddAccount" => {
                let (token,): (Zeroizing<String>,) = decode(args)?;
                accounts::with(async |p| reply(p.add(&token).await?)).await
            }
            "ChooseAppKey" => {
                none(args)?;
                self.choose_app_key().await
            }
            "ForgetAppKey" => {
                none(args)?;
                self.forget_app_key();
                Ok(Value::Null)
            }
            "AppInstallations" => {
                let (app,) = decode(args)?;
                self.app_installations(app).await
            }
            "AddApp" => {
                let (app, installation) = decode(args)?;
                self.add_app(app, installation).await
            }
            "RotateAppKey" => {
                let (id,): (String,) = decode(args)?;
                self.rotate_app_key(&id).await
            }
            "CLISessions" => {
                none(args)?;
                reply(ghrunner_core::accounts::cli_sessions().await?)
            }
            "ConnectCLI" => {
                let (login,): (String,) = decode(args)?;
                accounts::with(async |p| reply(p.add_cli(&login).await?)).await
            }
            "RotateAccount" => {
                let (id, token): (String, Zeroizing<String>) = decode(args)?;
                accounts::with(async |p| reply(p.rotate(&id, &token).await?)).await
            }
            "RemoveAccount" => {
                let (id,): (String,) = decode(args)?;
                accounts::with(async |p| reply(p.remove(&id)?)).await
            }
            "RenameAccount" => {
                let (id, name): (String, String) = decode(args)?;
                accounts::with(async |p| reply(p.rename(&id, &name)?)).await
            }
            "SetDefaultAccount" => {
                let (id,): (String,) = decode(args)?;
                accounts::with(async |p| reply(p.set_default(&id)?)).await
            }
            "VerifyAccount" => {
                let (id,): (String,) = decode(args)?;
                reply(within(30, async { accounts::client(&id).await?.self_user().await }).await?)
            }
            "BrowserAuthorizationConfigured" => {
                none(args)?;
                reply(ghrunner_core::accounts::device_configured())
            }
            "StartBrowserAuthorization" => {
                let (private_repos,) = decode(args)?;
                self.start_browser(private_repos).await
            }
            "FinishBrowserAuthorization" => {
                let (id,): (String,) = decode(args)?;
                self.finish_browser(&id).await
            }
            "ProbeCredential" => {
                let (token, scope, owner, repository): (Zeroizing<String>, String, String, String) = decode(args)?;
                let client = ghrunner_core::githubapi::Client::new(&token)?;
                reply(within(45, client.validate_access(&scope, &owner, &repository)).await?)
            }
            "ProbeAccount" => {
                let (id, scope, owner, repository): (String, String, String, String) = decode(args)?;
                let client = accounts::client(&id).await?;
                reply(within(45, client.validate_access(&scope, &owner, &repository)).await?)
            }
            "Inventory" => {
                let (id, kind, scope, target): (String, String, String, String) = decode(args)?;
                let endpoint = accounts::inventory_endpoint(&kind, &scope, &target)?;
                reply(within(30, accounts::inventory(&id, &kind, &endpoint)).await?)
            }
            "Groups" => {
                let (id, scope, target): (String, String, String) = decode(args)?;
                reply(within(30, async { accounts::client(&id).await?.runner_groups(&scope, &target).await }).await?)
            }
            "InspectRunner" => {
                let (id, scope, target, runner): (String, String, String, String) = decode(args)?;
                reply(within(30, async { accounts::client(&id).await?.inspect_runner(&scope, &target, &runner).await }).await?)
            }
            "SetRunnerLabels" => {
                let (id, scope, target, runner, labels): (String, String, String, String, Option<Vec<String>>) = decode(args)?;
                let labels = labels.unwrap_or_default();
                reply(within(60, async { accounts::client(&id).await?.set_labels(&scope, &target, &runner, &labels).await }).await?)
            }
            "DeleteRemoteRunner" => {
                let (id, scope, target, runner): (String, String, String, String) = decode(args)?;
                reply(within(60, async { accounts::client(&id).await?.delete_runner(&scope, &target, &runner).await }).await?)
            }
            "SetRunnerGroup" => {
                let (id, scope, target, group, runner, member): (String, String, String, i64, i64, bool) = decode(args)?;
                reply(within(60, async { accounts::client(&id).await?.set_group_membership(&scope, &target, group, runner, member).await }).await?)
            }
            "RunnerJobs" => {
                let (id, repository, runner): (String, String, String) = decode(args)?;
                reply(within(60, async { accounts::client(&id).await?.runner_jobs(&repository, &runner, 10).await }).await?)
            }
            "ParseRunnerTarget" => {
                let (url, name): (String, String) = decode(args)?;
                runners::parse_target(&url, &name)
            }
            "LocalRunners" => {
                let (account,): (String,) = decode(args)?;
                reply(runners::with_github(runners::inventory().await?, &account).await)
            }
            "HostHealth" => {
                let (account,): (String,) = decode(args)?;
                reply(runners::health(runners::with_github(runners::inventory().await?, &account).await).await?)
            }
            "AdoptRunnerRequest" => {
                let (folder, account): (String, String) = decode(args)?;
                runners::adopt_candidate(runners::adopt_request(folder).await?, &account).await
            }
            "InstallOnComputer" => {
                let (computer, product): (String, String) = decode(args)?;
                reply(self.install_on_computer(&computer, &product).await?)
            }
            "SSHComputers" => {
                none(args)?;
                reply(blocking(ssh_config::computers).await?)
            }
            "UpdatePreferences" => {
                none(args)?;
                reply(ghrunner_core::appupdate::preferences().await?)
            }
            "SaveUpdatePreferences" => {
                let (channel, hours) = decode(args)?;
                reply(ghrunner_core::appupdate::set_preferences(ghrunner_core::appupdate::Preferences { channel, hours }).await?)
            }
            "CheckUpdate" => {
                none(args)?;
                reply(ghrunner_core::appupdate::check(VERSION, &updates::channel().await?, "desktop").await?)
            }
            "UpdatePackage" => {
                let (download,) = decode(args)?;
                self.update_package(download).await
            }
            "Background" => {
                none(args)?;
                self.background().await
            }
            "SetBackground" => {
                let (want,) = decode(args)?;
                self.set_background(want).await
            }
            _ => bail!("the app has no function {method:?}"),
        }
    }

    /// Reports the steps of an operation under a runner's name.
    fn follow(&self, runner: &str) -> impl Fn(&Step) + Send + Sync + use<> {
        let (shell, runner) = (self.shell.clone(), runner.to_owned());
        move |step| shell.progress(json!({"runner": runner, "step": step}))
    }

    fn steps(&self, runner: &str) -> impl Fn(Step) + Send + Sync + use<> {
        let follow = self.follow(runner);
        move |step| follow(&step)
    }

    async fn choose(&self, choice: Choice) -> Result<Option<PathBuf>> {
        let shell = self.shell.clone();
        blocking(move || shell.choose(choice)).await
    }
}

/// Calls that act on one computer only, answered the same way for this window
/// and for another computer's.
const SHARED: [&str; 22] = [
    "Version",
    "RunnerDefaults",
    "PreviewRunner",
    "PlanRunnerControl",
    "PlanRunnerUpdate",
    "PlanRunnerRemoval",
    "PlanRunnerRename",
    "PlanRunnerScale",
    "PlanRunnerRegister",
    "PlanRunnerClean",
    "PlanRunnerUser",
    "ChangeRunnerUser",
    "ControlRunner",
    "RepairRunner",
    "UpdateRunner",
    "BulkRunners",
    "CleanRunner",
    "RunnerLogs",
    "RunnerDependencies",
    "InstallRunnerDependencies",
    "CloneRunnerRequest",
    "Preflight",
];

/// Reads the arguments of a call: exactly the ones it takes. In objects null
/// means not set.
fn decode<T: DeserializeOwned>(args: Args) -> Result<T> {
    let mut args = Value::Array(args);
    json::drop_nulls(&mut args);
    serde_json::from_value(args).map_err(|_| anyhow!("invalid request"))
}

fn none(args: Args) -> Result<()> {
    if args.is_empty() { Ok(()) } else { bail!("invalid request") }
}

fn reply(value: impl Serialize) -> Result<Value> {
    Ok(serde_json::to_value(value)?)
}

/// Work that may take long and must not hold up the rest.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    task::blocking(move |_| work()).await
}

async fn within<T>(seconds: u64, work: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(Duration::from_secs(seconds), work).await.unwrap_or_else(|_| Err(anyhow!("no answer within {seconds} seconds")))
}
