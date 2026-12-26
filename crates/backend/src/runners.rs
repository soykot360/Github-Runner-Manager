//! The runners of this computer.
use crate::{Args, Backend, Backup, Choice, accounts, blocking, decode, none, reply, within};
use anyhow::{Result, bail};
use ghrunner_core::files::{read_limited, write_new};
use ghrunner_core::githubapi::{Client, removed_host, required_permission};
use ghrunner_core::runners::{
    self as core, Check, DockerInfo, Health, HelperResult, PreparedRename, Record, RemoveOptions, Request, ReviewItem, Status, Target, TokenSource, account_token, static_token,
    token_source,
};
use ghrunner_core::{platform, runnerpkg, task, vault};
use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::LazyLock;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

/// What this computer supports, for the form that adds a runner.
#[derive(Serialize)]
struct Defaults {
    name: String,
    os: &'static str,
    base: String,
    docker: DockerInfo,
    supported: bool,
    /// The runner release this app installs by default.
    runner_version: &'static str,
}

fn defaults() -> Defaults {
    let docker = core::native_host().docker();
    Defaults { name: default_name(&core::hostname()), os: platform::os(), base: core::base(), docker, supported: true, runner_version: runnerpkg::VERSION }
}

pub fn default_name(host: &str) -> String {
    static OTHER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^A-Za-z0-9._-]+").unwrap());
    let name = OTHER.replace_all(host.split('.').next().unwrap_or_default(), "-");
    let name = name.trim_matches(['-', '.', '_']);
    if name.is_empty() { "runner".into() } else { name.chars().take(40).collect() }
}

pub fn parse_target(url: &str, name: &str) -> Result<Value> {
    let target = core::parse_target(url)?;
    let mut info = json!({"target": target, "url": target.url(), "settings_url": target.settings_url(), "permission": required_permission(&target.scope)});
    let user = core::default_user(name);
    if !user.is_empty() {
        info["default_user"] = user.into();
    }
    Ok(info)
}

pub async fn inventory() -> Result<Vec<Status>> {
    blocking(|| Ok(core::inventory())).await
}

pub async fn health(found: Vec<Status>) -> Result<Health> {
    blocking(move || Ok(core::host_health(found))).await
}

/// A client for a saved account. host comes from a runner's record; an
/// Enterprise host saved by an older version is refused, never contacted.
async fn client_for(account: &str, host: &str) -> Result<Client> {
    if host != "github.com" {
        return Err(removed_host(host));
    }
    accounts::client(account).await
}

/// Adds what GitHub reports about each runner; failures are told per runner.
pub async fn with_github(mut found: Vec<Status>, account: &str) -> Vec<Status> {
    if account.is_empty() {
        return found;
    }
    for runner in &mut found {
        let request = &runner.record.request;
        if request.target.host.is_empty() {
            continue; // its record can't be read, which its problem already says
        }
        match within(20, async { core::find_remote(&client_for(account, &request.target.host).await?, &request.target, &request.name).await }).await {
            Ok(remote) => runner.github = Some(remote),
            Err(e) => runner.problem = format!("{} GitHub: {e:#}", runner.problem).trim().to_owned(),
        }
    }
    found
}

pub async fn adopt_request(folder: String) -> Result<Request> {
    blocking(move || core::adopt_request(&folder, vec![])).await
}

/// A runner set up by hand, ready to be taken over. With an account it also
/// has the runner's own labels, and whether it is running a job.
pub async fn adopt_candidate(mut request: Request, account: &str) -> Result<Value> {
    if account.is_empty() {
        return Ok(json!({"request": request, "busy": false, "checked": false}));
    }
    let found = within(60, async { core::find_remote(&client_for(account, "github.com").await?, &request.target, &request.name).await }).await?;
    request.labels.extend(found.labels.into_iter().filter(|l| l.kind == "custom").map(|l| l.name));
    Ok(json!({"request": request, "busy": found.busy, "checked": true}))
}

/// The pasted token, or one the account requests. The account is opened only
/// when a token is actually needed.
fn source(account: &str, token: String, target: &Target, removal: bool) -> TokenSource<'static> {
    if account.is_empty() {
        return static_token(token);
    }
    let (account, target) = (account.to_owned(), target.clone());
    token_source(move || async move { account_token(client_for(&account, &target.host).await?, target, removal)().await })
}

pub async fn mint_token(cancel: &CancellationToken, account: &str, target: &Target, removal: bool) -> Result<String> {
    task::until(cancel, source(account, String::new(), target, removal)()).await
}

/// Applies label and group changes with the account.
pub async fn change_on_github(cancel: &CancellationToken, record: &Record, want: &Request, account: &str) -> Result<()> {
    if !core::changes_github(record, want) {
        return Ok(());
    }
    if account.is_empty() {
        bail!("changing labels or the group needs a connected account");
    }
    let host = if record.request.target.host.is_empty() { "github.com" } else { &record.request.target.host };
    task::until(cancel, async { core::reconfigure_on_github(&client_for(account, host).await?, record, want).await }).await
}

/// What a rename needs from GitHub: the account requests the two tokens,
/// otherwise they are the pasted ones.
pub async fn prepare_rename(
    cancel: &CancellationToken, record: &Record, to: &str, account: &str, registration: String, removal: String, force: bool,
) -> Result<PreparedRename> {
    if account.is_empty() {
        return Ok(PreparedRename { request: core::renamed_request(record, to)?, registration, removal });
    }
    task::until(cancel, async { core::prepare_rename(&client_for(account, &record.request.target.host).await?, record, to, force).await }).await
}

/// Finishes a forced removal with the account, when the runner could not
/// unregister itself.
pub async fn delete_left_over(mut record: Record, unregister: bool, account: &str) -> Record {
    if account.is_empty() || !unregister || !record.registered || record.left.is_empty() {
        return record;
    }
    let host = record.request.target.host.clone();
    let deleted = async { core::delete_left_over(&client_for(account, &host).await?, &mut record).await }.await;
    if let Err(e) = deleted {
        record.left.push(format!("GitHub: {e:#}"));
    }
    record
}

pub async fn load(name: &str) -> Result<Record> {
    let name = name.to_owned();
    blocking(move || core::load_record(&name)).await
}

/// Drops the summary error once every runner has its own result: a rejected
/// call would lose which runners failed and why.
pub fn bulk_results(results: Vec<HelperResult>, outcome: Result<()>, wanted: usize) -> Result<Vec<HelperResult>> {
    if results.len() != wanted {
        outcome?;
    }
    Ok(results)
}

impl Backend {
    /// Answers the calls that act on one computer only.
    pub(crate) async fn shared(&self, cancel: &CancellationToken, method: &str, args: Args) -> Result<Value> {
        match method {
            "Version" => none(args).and_then(|()| reply(platform::VERSION)),
            "RunnerDefaults" => {
                none(args)?;
                reply(blocking(|| Ok(defaults())).await?)
            }
            "PreviewRunner" => {
                let (request, account): (Request, String) = decode(args)?;
                let credential = if account.is_empty() {
                    format!("Registration token from {}", request.target.settings_url())
                } else {
                    format!("Saved account; it requests a registration token just before registering ({})", required_permission(&request.target.scope))
                };
                reply(blocking(move || core::preview(&request, &credential)).await?)
            }
            // Describes start, stop, restart, enable, disable or repair before it runs.
            "PlanRunnerControl" => {
                let (name, action): (String, String) = decode(args)?;
                plan(move || if action == "repair" { core::plan_repair(&name) } else { core::plan_control(&name, &action) }).await
            }
            "PlanRunnerUpdate" => {
                let (name, version, rollback): (String, String, bool) = decode(args)?;
                reply(task::until(cancel, core::plan_update(&name, &version, rollback)).await?)
            }
            "PlanRunnerRemoval" => {
                let (name, options): (String, RemoveOptions) = decode(args)?;
                plan(move || core::plan_removal(&name, &options)).await
            }
            "PlanRunnerRename" => {
                let (name, to): (String, String) = decode(args)?;
                plan(move || core::plan_rename(&name, &to)).await
            }
            "PlanRunnerScale" => {
                let (name, jobs): (String, usize) = decode(args)?;
                let work = move || {
                    let scale = core::plan_scale(&name, jobs)?;
                    let mut plan = reply(&scale)?;
                    plan["review"] = reply(scale.review(&name)?)?;
                    Ok(plan)
                };
                blocking(work).await
            }
            "PlanRunnerRegister" => {
                let (name,): (String,) = decode(args)?;
                plan(move || core::plan_register(&name)).await
            }
            "PlanRunnerClean" => {
                let (name,): (String,) = decode(args)?;
                plan(move || core::plan_clean(&name)).await
            }
            "PlanRunnerUser" => {
                let (name, user, create): (String, String, bool) = decode(args)?;
                plan(move || core::plan_change_user(&name, &user, create)).await
            }
            "ChangeRunnerUser" => {
                let (name, user, create, force): (String, String, bool, bool) = decode(args)?;
                reply(core::change_user_host(cancel, &name, &user, create, force, &self.steps(&name)).await?)
            }
            "ControlRunner" => {
                let (name, action, force): (String, String, bool) = decode(args)?;
                core::control_runner(cancel, &name, &action, force).await?;
                self.expect_stopped(&action, &name);
                Ok(Value::Null)
            }
            "RepairRunner" => {
                let (name, force): (String, bool) = decode(args)?;
                reply(core::repair_runner(cancel, &name, force, &self.steps(&name)).await?)
            }
            // Switches to another verified official version ("latest", an exact
            // one, or "" for the pinned one), or back to the one before.
            "UpdateRunner" => {
                let (name, mut version, rollback, force): (String, String, bool, bool) = decode(args)?;
                let steps = self.steps(&name);
                if rollback {
                    return reply(core::rollback_runner_version(cancel, &name, force, &steps).await?);
                }
                if version == "latest" {
                    version = task::until(cancel, runnerpkg::latest()).await?;
                }
                reply(core::update_runner_version(cancel, &name, &version, force, &steps).await?)
            }
            "BulkRunners" => {
                let (action, names, force, version): (String, Vec<String>, bool, String) = decode(args)?;
                reply(self.bulk(cancel, &action, &names, force, &version).await?)
            }
            // Deletes what jobs left in the work folder and says what it freed.
            "CleanRunner" => {
                let (name, force): (String, bool) = decode(args)?;
                reply(core::clean_host(cancel, &name, force, &self.steps(&name)).await?)
            }
            "RunnerLogs" => {
                let (name,): (String,) = decode(args)?;
                reply(core::runner_logs(cancel, &name, 300).await?)
            }
            // The libraries InstallRunnerDependencies would install.
            "RunnerDependencies" => {
                none(args)?;
                reply(blocking(|| core::native_host().missing_dependencies(None)).await?)
            }
            "InstallRunnerDependencies" => {
                none(args)?;
                reply(core::install_dependencies(cancel).await?)
            }
            "CloneRunnerRequest" => {
                let (from, name): (String, String) = decode(args)?;
                reply(blocking(move || core::clone_request(&from, &name)).await?)
            }
            "Preflight" => {
                let (url, workspace): (String, String) = decode(args)?;
                let request = Request { target: core::parse_target(&url)?, name: default_name(&core::hostname()), workspace, ..Request::default() };
                let checks: Vec<Check> = task::until(cancel, async { Ok(core::preflight(&request).await) }).await?;
                reply(checks)
            }
            _ => bail!("this version of GitHub Runner Manager cannot do that for another computer"),
        }
    }

    async fn bulk(&self, cancel: &CancellationToken, action: &str, names: &[String], force: bool, version: &str) -> Result<Vec<HelperResult>> {
        if names.is_empty() {
            bail!("choose at least one runner");
        }
        let requests = core::bulk_requests(action, names, force, version, &RemoveOptions { force, ..RemoveOptions::default() })?;
        let wanted = requests.len();
        let (results, outcome) = core::batch(cancel, requests, &self.steps("bulk")).await;
        for (name, _) in names.iter().zip(&results).filter(|(_, r)| r.error.is_empty()) {
            self.expect_stopped(action, name);
        }
        bulk_results(results, outcome, wanted)
    }

    /// Remembers that a person stopped this runner here, which is not a
    /// problem to tell them about.
    fn expect_stopped(&self, action: &str, name: &str) {
        let mut stopped = self.stopped.lock().unwrap();
        match action {
            "stop" => drop(stopped.insert(name.to_owned())),
            "start" | "restart" | "repair" => drop(stopped.remove(name)),
            _ => {}
        }
    }

    /// Sets up or resumes a runner. Without an account, token is the one
    /// pasted from GitHub.
    pub(crate) async fn add_runner(&self, cancel: &CancellationToken, request: Request, account: &str, token: String) -> Result<Record> {
        core::add(cancel, &request, source(account, token, &request.target, false), &self.steps(&request.name)).await
    }

    pub(crate) async fn remove_runner(&self, cancel: &CancellationToken, name: &str, mut options: RemoveOptions, account: &str, token: String) -> Result<Record> {
        options.token.clear();
        let source = match load(name).await {
            Ok(record) => options.unregister.then(|| source(account, token, &record.request.target, true)),
            Err(e) if !options.force => return Err(e),
            Err(_) => {
                options.unregister = false; // a damaged record names no target to unregister from
                None
            }
        };
        let unregister = options.unregister;
        let record = core::uninstall(cancel, name, options, source, &self.steps(name)).await?;
        Ok(delete_left_over(record, unregister, account).await)
    }

    pub(crate) async fn rename_runner(
        &self, cancel: &CancellationToken, name: &str, to: &str, account: &str, registration: String, removal: String, force: bool,
    ) -> Result<Record> {
        let prepared = prepare_rename(cancel, &load(name).await?, to, account, registration, removal, force).await?;
        core::rename_host(cancel, name, prepared, force, &self.steps(name)).await
    }

    /// Registers a runner again that GitHub no longer has.
    pub(crate) async fn register_runner(&self, cancel: &CancellationToken, name: &str, account: &str, mut token: String, force: bool) -> Result<Record> {
        let record = load(name).await?;
        if !account.is_empty() {
            token = mint_token(cancel, account, &record.request.target, false).await?;
        }
        core::register_host(cancel, name, token, force, &self.steps(name)).await
    }

    /// Changes folders, Docker, start at boot, outbound, labels and group in
    /// place. Labels and group are changed on GitHub with the account.
    pub(crate) async fn reconfigure_runner(&self, cancel: &CancellationToken, want: Request, account: String, force: bool) -> Result<Record> {
        let checked = want.clone();
        let record = blocking(move || core::check_reconfigure(&checked)).await?;
        change_on_github(cancel, &record, &want, &account).await?;
        core::reconfigure_host(cancel, &want, force, &self.steps(&want.name)).await
    }

    /// Saves an encrypted backup of the runner journals, roles and saved
    /// permissions, or restores one, on this computer or the given one. A
    /// version 1 file needs no passphrase.
    pub(crate) async fn runner_state(&self, computer: Option<&str>, cancel: &CancellationToken, passphrase: Zeroizing<String>, restore: bool) -> Result<Value> {
        let choice = if restore { Choice::Open(Backup::RunnerState) } else { Choice::Save(Backup::RunnerState) };
        let Some(path) = task::until(cancel, self.choose(choice)).await? else {
            return Ok(json!({"path": ""}));
        };
        if restore {
            let file = path.clone();
            let state = blocking(move || core::open_state_backup(&read_limited(&file, core::MAX_STATE_FILE)?, passphrase.as_bytes())).await?;
            let report = match computer {
                None => core::restore_state(cancel, state).await?,
                Some(computer) => self.call_host(cancel, computer, None, "RestoreState", vec![reply(state)?]).await?,
            };
            return Ok(json!({"path": path, "report": report}));
        }
        vault::check_passphrase(passphrase.as_bytes())?; // before asking for authorization
        let state: core::StateBackup = match computer {
            None => core::backup_state(cancel).await?,
            Some(computer) => self.call_host(cancel, computer, None, "BackupState", vec![]).await?,
        };
        let file = path.clone();
        let count = blocking(move || write_new(&file, &core::seal_state_backup(&state, passphrase.as_bytes())?).map(|()| state.records.len())).await?;
        Ok(json!({"path": path, "runners": count}))
    }
}

async fn plan(work: impl FnOnce() -> Result<Vec<ReviewItem>> + Send + 'static) -> Result<Value> {
    reply(blocking(work).await?)
}
