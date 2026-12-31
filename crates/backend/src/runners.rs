//! The runners of this computer.
use crate::{Args, Backend, Backup, Choice, accounts, blocking, decode, none, reply, within};
use anyhow::{Result, anyhow, bail};
use futures_util::{StreamExt, stream};
use ghrunner_core::files::{read_limited, write_new};
use ghrunner_core::githubapi::{Client, removed_host, required_permission};
use ghrunner_core::runners::{
    self as core, Check, DockerInfo, Health, HelperResult, PreparedRename, Record, RemoveOptions, Request, ReviewItem, Status, Synced, Target, TokenSource, account_token, static_token,
    token_source,
};
use ghrunner_core::toolchain::{Tool, valid_spec};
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
pub(crate) async fn client_for(account: &str, host: &str) -> Result<Client> {
    if host != "github.com" {
        return Err(removed_host(host));
    }
    accounts::client(account).await
}

/// Adds what GitHub reports about each runner; failures are told per runner.
pub async fn with_github(found: Vec<Status>, account: &str) -> Vec<Status> {
    if account.is_empty() || found.is_empty() {
        return found;
    }
    let client = within(20, client_for(account, "github.com")).await.map_err(|e| format!("{e:#}"));
    let ask = async |mut runner: Status| {
        let Target { host, .. } = &runner.record.request.target;
        if host.is_empty() {
            return runner; // its record can't be read, which its problem already says
        }
        let answer = match &client {
            _ if host != "github.com" => Err(removed_host(host)),
            Ok(client) => within(20, core::find_remote(client, &runner.record.request.target, &runner.record.request.name)).await,
            Err(e) => Err(anyhow!(e.clone())),
        };
        match answer {
            Ok(remote) => runner.github = Some(remote),
            Err(e) => runner.problem = format!("{} GitHub: {e:#}", runner.problem).trim().to_owned(),
        }
        runner
    };
    // A few at a time, so that a long list neither waits for each one nor floods GitHub.
    stream::iter(found.into_iter().map(ask)).buffered(8).collect().await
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

/// Changes a runner and its copies: GitHub's part with the account, or with
/// the pasted token, around apply, which changes the computer they are on.
pub async fn sync<F: Future<Output = Result<Vec<Record>>>>(
    cancel: &CancellationToken, account: &str, token: &str, all: Vec<Synced>, apply: impl FnOnce(Vec<(Request, String)>) -> F,
) -> Result<Record> {
    // The account is opened only when it is needed.
    let client = if account.is_empty() || !core::needs_github(&all) { None } else { Some(task::until(cancel, client_for(account, "github.com")).await?) };
    core::sync(cancel, client.as_ref(), token, all, apply).await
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
            "PlanReconfigure" => {
                let (want,): (Request,) = decode(args)?;
                plan(move || core::plan_sync(&want)).await
            }
            // What the runners of one user share: its profile, Docker access and outbound limit.
            "PlanEditUser" => {
                let (to,): (Request,) = decode(args)?;
                plan(move || core::plan_edit_user(&to)).await
            }
            "EditUser" => {
                let (to, force): (Request, bool) = decode(args)?;
                reply(core::edit_user_host(cancel, &to, force, &self.steps(&to.user)).await?)
            }
            "ChangeRunnerUser" => {
                let (name, user, create, force): (String, String, bool, bool) = decode(args)?;
                reply(core::change_user_host(cancel, &name, &user, create, force, &self.steps(&name)).await?)
            }
            "ControlRunner" => {
                let (name, action, force): (String, String, bool) = decode(args)?;
                core::control_runner(cancel, &name, &action, force).await?;
                self.expect_stopped("", &action, &name);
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
            "ScheduleClean" => {
                let (name, days): (String, i64) = decode(args)?;
                reply(core::schedule_clean_host(cancel, &name, days).await?)
            }
            "BackupSchedule" => {
                none(args)?;
                reply(blocking(core::backup_schedule).await?)
            }
            "ScheduleBackup" => {
                let (want, passphrase): (core::BackupSchedule, String) = decode(args)?;
                core::schedule_backup_host(cancel, want, passphrase).await?;
                reply(blocking(core::backup_schedule).await?)
            }
            "Toolchains" => {
                none(args)?;
                reply(blocking(core::load_tool_state).await?)
            }
            "ToolVersions" => {
                let (tool,): (String,) = decode(args)?;
                let platform = core::tool_platform();
                reply(task::until(cancel, Tool::lookup(&tool)?.versions(&platform)).await?)
            }
            "ChangeToolchain" => {
                let (wanted,): (core::ToolRequest,) = decode(args)?;
                Tool::lookup(&wanted.tool)?;
                valid_spec(&wanted.spec)?;
                let (state, result) = core::change_toolchain(cancel, wanted, &self.steps("toolchain")).await;
                result?;
                reply(state)
            }
            "Access" => {
                let (action, role, kind, name): (String, String, String, String) = decode(args)?;
                reply(core::access(cancel, &action, &role, &kind, &name).await?)
            }
            // list gives JSON, verify a report, export JSON Lines.
            "Audit" => {
                let (action, limit): (String, i64) = decode(args)?;
                reply(core::audit(cancel, &action, limit).await?)
            }
            // Compares a fleet file with the runners here; without one it gives them as a file.
            "PlanFleet" => {
                let (text,): (String,) = decode(args)?;
                blocking(move || {
                    if text.is_empty() {
                        return Ok(json!({"file": core::export_fleet(&installed()?)?}));
                    }
                    Ok(json!({"plan": plan_fleet(&text)?}))
                })
                .await
            }
            "RunnerUsage" => {
                let (name,): (String,) = decode(args)?;
                reply(core::runner_usage(cancel, &name).await?)
            }
            "RunnerLogs" => {
                // Versions before 1.2 send no number of lines.
                let (name, lines): (String, i64) = if args.len() == 1 { decode::<(String,)>(args).map(|(name,)| (name, 300))? } else { decode(args)? };
                reply(core::runner_logs(cancel, &name, lines).await?)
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
            self.expect_stopped("", action, name);
        }
        bulk_results(results, outcome, wanted)
    }

    /// The same for a call that another computer has answered.
    pub(crate) fn stopped_elsewhere(&self, computer: &str, method: &str, args: Args, answer: &Value) {
        if method == "WhenIdle"
            && let Ok((_, method, args)) = decode::<(String, String, Args)>(args.clone())
        {
            self.stopped_elsewhere(computer, &method, args, answer);
        } else if method == "ControlRunner"
            && let Ok((name, action, _)) = decode::<(String, String, bool)>(args.clone())
        {
            self.expect_stopped(computer, &action, &name);
        } else if method == "BulkRunners"
            && let (Some(action), Some(names)) = (args.first().and_then(Value::as_str), args.get(1).and_then(Value::as_array))
        {
            for (name, result) in names.iter().filter_map(Value::as_str).zip(answer.as_array().into_iter().flatten()) {
                if result["error"].as_str().unwrap_or_default().is_empty() {
                    self.expect_stopped(computer, action, name);
                }
            }
        }
    }

    /// Remembers that a person stopped this runner here, which is not a
    /// problem to tell them about.
    fn expect_stopped(&self, computer: &str, action: &str, name: &str) {
        let mut stopped = self.stopped.lock().unwrap();
        let stopped = stopped.entry(computer.to_owned()).or_default();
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

    /// Changes any setting of a runner but its name, and of its copies.
    pub(crate) async fn reconfigure_runner(&self, cancel: &CancellationToken, want: Request, account: String, force: bool, token: String) -> Result<Record> {
        let steps = self.steps(&want.name);
        let all = blocking(move || core::synced(&want)).await?;
        sync(cancel, &account, &token, all, |wanted| core::sync_host(cancel, wanted, force, &steps)).await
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

/// The runners here as they are now.
fn installed() -> Result<Vec<core::Record>> {
    Ok(core::list_strict()?.into_iter().map(core::as_installed).collect())
}

fn plan_fleet(text: &str) -> Result<Vec<core::FleetChange>> {
    let (want, prune) = core::parse_fleet(text.as_bytes())?;
    Ok(core::plan_fleet(&want, prune, &installed()?))
}

impl Backend {
    /// Makes the runners here match a fleet file. What was done comes back even when a step failed.
    pub(crate) async fn apply_fleet(&self, cancel: &CancellationToken, text: String, account: &str, force: bool) -> Result<Value> {
        let plan = blocking(move || plan_fleet(&text)).await?;
        let steps = self.steps("fleet");
        // Its borrowed account closure can't move between threads, so this thread stays with it.
        let work = core::apply_fleet(cancel, plan, async |host| client_for(account, host).await, force, &steps);
        let (done, result) = tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(work));
        Ok(json!({"plan": done, "error": result.err().map(|e| format!("{e:#}")).unwrap_or_default()}))
    }
}
