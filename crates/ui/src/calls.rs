//! Every call the page makes, and what the answers say about accounts and runners.

use serde::de::DeserializeOwned;
use std::collections::HashMap;
use serde_json::{Value, json};

use crate::api::*;
use crate::computers::Names;

/// Calls that act on a computer go to the chosen one. Accounts and settings always stay on this one.
fn host<T: DeserializeOwned + Default + 'static>(method: &str, args: Value) -> Call<T> {
    on(&current_address(), method, args)
}

fn github<T: DeserializeOwned + Default + 'static>(method: &str, args: Value) -> Call<T> {
    announced(call(method, args), false)
}

/// With wait (an id from use_waiting), the change starts once the runner's job has finished; stopping the call stops
/// the waiting.
fn change<T: DeserializeOwned + Default + 'static>(wait: &str, method: &str, args: Value) -> Call<T> {
    if wait.is_empty() { host(method, args) } else { host("WhenIdle", json!([wait, method, args])) }
}

macro_rules! calls {
    ($($(#[$meta:meta])* $kind:ident $name:ident($($arg:ident: $type:ty),*) -> $answer:ty = $method:literal;)*) => {
        $($(#[$meta])* pub fn $name($($arg: $type),*) -> Call<$answer> { $kind($method, json!([$($arg),*])) })*
    };
}

calls! {
    call probe_credential(token: &str, scope: &str, owner: &str, repo: &str) -> AccessReport = "ProbeCredential";
    call probe_account(id: &str, scope: &str, owner: &str, repo: &str) -> AccessReport = "ProbeAccount";
    call update_preferences() -> UpdatePreferences = "UpdatePreferences";
    call save_update_preferences(channel: &str, hours: i64) -> Value = "SaveUpdatePreferences";
    call check_update() -> UpdateResult = "CheckUpdate";
    call update_package(download: bool) -> UpdateResult = "UpdatePackage";
    call install_update(version: &str, source: &str, digest: &str) -> UpdateResult = "InstallUpdate";
    call ssh_computers() -> Vec<String> = "SSHComputers";
    /// The product is cli, desktop or installed.
    call install_on_computer(address: &str, product: &str) -> String = "InstallOnComputer";
    call version() -> String = "Version";
    call profile_backup(passphrase: &str, restore: bool) -> ProfileBackup = "ProfileBackup";
    host runner_state(passphrase: &str, restore: bool) -> RunnerStateResult = "RunnerState";
    call accounts() -> Vec<Account> = "Accounts";
    call browser_configured() -> bool = "BrowserAuthorizationConfigured";
    call browser_start(private_repos: bool) -> DevicePrompt = "StartBrowserAuthorization";
    call browser_finish(id: &str) -> Account = "FinishBrowserAuthorization";
    call cli_sessions() -> Vec<CliSession> = "CLISessions";
    call connect_cli(login: &str) -> Account = "ConnectCLI";
    call add_account(token: &str) -> Account = "AddAccount";
    call choose_app_key() -> AppKey = "ChooseAppKey";
    call forget_app_key() -> Value = "ForgetAppKey";
    call app_installations(app: i64) -> AppChoice = "AppInstallations";
    call add_app(app: i64, installation: i64) -> Account = "AddApp";
    call rotate_app_key(id: &str) -> Value = "RotateAppKey";
    call rename_account(id: &str, name: &str) -> Value = "RenameAccount";
    call set_default(id: &str) -> Value = "SetDefaultAccount";
    call remove_account(id: &str) -> Value = "RemoveAccount";
    call rotate_account(id: &str, token: &str) -> Value = "RotateAccount";
    call verify_account(id: &str) -> Owner = "VerifyAccount";
    call groups(id: &str, scope: &str, target: &str) -> Vec<InventoryItem> = "Groups";
    /// The view is repositories, organizations or runners.
    call inventory(id: &str, view: &str, scope: &str, target: &str) -> Vec<InventoryItem> = "Inventory";
    call inspect_runner(id: &str, scope: &str, target: &str, runner: &str) -> RunnerDetails = "InspectRunner";
    host runner_defaults() -> RunnerDefaults = "RunnerDefaults";
    call parse_runner_target(url: &str, name: &str) -> TargetInfo = "ParseRunnerTarget";
    host preview_runner(request: &RunnerRequest, account: &str) -> RunnerPlan = "PreviewRunner";
    /// Stopping it stops setup before its next step; running it again resumes.
    host add_runner(request: &RunnerRequest, account: &str, token: &str) -> RunnerRecord = "AddRunner";
    host local_runners(account: &str) -> Vec<LocalRunner> = "LocalRunners";
    host plan_runner_clean(name: &str) -> Vec<ReviewItem> = "PlanRunnerClean";
    host plan_runner_register(name: &str) -> Vec<ReviewItem> = "PlanRunnerRegister";
    host register_runner(name: &str, account: &str, token: &str, force: bool) -> RunnerRecord = "RegisterRunner";
    /// Describes start, stop, restart, enable, disable or repair before it runs; changes nothing.
    host plan_runner_control(name: &str, action: &str) -> Vec<ReviewItem> = "PlanRunnerControl";
    host plan_runner_update(name: &str, version: &str, rollback: bool) -> Vec<ReviewItem> = "PlanRunnerUpdate";
    host plan_runner_removal(name: &str, options: &RemoveOptions) -> Vec<ReviewItem> = "PlanRunnerRemoval";
    host remove_runner(name: &str, options: &RemoveOptions, account: &str, token: &str) -> RunnerRecord = "RemoveRunner";
    host runner_dependencies() -> Vec<String> = "RunnerDependencies";
    host install_runner_dependencies() -> String = "InstallRunnerDependencies";
    github set_runner_labels(account: &str, scope: &str, target: &str, runner: &str, labels: &[String]) -> Vec<Label> = "SetRunnerLabels";
    github delete_remote_runner(account: &str, scope: &str, target: &str, runner: &str) -> Value = "DeleteRemoteRunner";
    github set_runner_group(account: &str, scope: &str, target: &str, group: i64, runner: i64, member: bool) -> Value = "SetRunnerGroup";
    call runner_jobs(account: &str, scope: &str, target: &str, runner: &str, runs: i64) -> Vec<Job> = "RunnerJobs";
    call save_log(text: &str) -> String = "SaveLog";
    /// Empty when the person cancels.
    call choose_folder() -> String = "ChooseFolder";
    host plan_runner_rename(name: &str, to: &str) -> Vec<ReviewItem> = "PlanRunnerRename";
    /// What a change of settings does, before it is made.
    host plan_reconfigure(request: &RunnerRequest) -> Vec<ReviewItem> = "PlanReconfigure";
    /// The user, and the profile, Docker access and outbound limit all its runners get.
    host plan_edit_user(to: &RunnerRequest) -> Vec<ReviewItem> = "PlanEditUser";
    host edit_user(to: &RunnerRequest, force: bool) -> RunnerRecord = "EditUser";
    host plan_runner_user(name: &str, user: &str, create: bool) -> Vec<ReviewItem> = "PlanRunnerUser";
    /// An account requests both tokens; without one they are pasted from GitHub.
    host rename_runner(name: &str, to: &str, account: &str, registration: &str, removal: &str, force: bool) -> RunnerRecord = "RenameRunner";
    host plan_runner_scale(name: &str, jobs: i64) -> RunnerScale = "PlanRunnerScale";
    host clone_runner_request(source: &str, name: &str) -> RunnerRequest = "CloneRunnerRequest";
    host adopt_runner_request(folder: &str, account: &str) -> AdoptCandidate = "AdoptRunnerRequest";
    /// What the app on this computer does while its window is closed.
    call background() -> Background = "Background";
    call set_background(value: &Background) -> Value = "SetBackground";
    /// The other computers the app watches too, by SSH address, with their names.
    call watched_computers() -> Names = "WatchedComputers";
    call watch_computers(watched: &Names) -> Value = "WatchComputers";
    call alert_channels() -> AlertChannels = "AlertChannels";
    /// An empty address removes it.
    call save_webhook(url: &str) -> AlertChannels = "SaveWebhook";
    call save_mail(mail: Option<&Mail>) -> AlertChannels = "SaveMail";
    call test_alerts() -> Value = "TestAlerts";
    /// Asks for administrator authorization, as reading logs does.
    host runner_usage(name: &str) -> RunnerUsage = "RunnerUsage";
    /// Cleans the work folder every so many days; 0 ends it.
    host schedule_clean(name: &str, days: i64) -> RunnerRecord = "ScheduleClean";
    host backup_schedule() -> BackupSchedule = "BackupSchedule";
    /// 0 days end it. An empty passphrase keeps the one before.
    host schedule_backup(schedule: &BackupSchedule, passphrase: &str) -> BackupSchedule = "ScheduleBackup";
    host toolchains() -> Toolchains = "Toolchains";
    host tool_versions(tool: &str) -> Vec<String> = "ToolVersions";
    host change_toolchain(wanted: &ToolRequest) -> Toolchains = "ChangeToolchain";
    /// The action is list, grant or revoke; the kind is user or group.
    host access(action: &str, role: &str, kind: &str, name: &str) -> AccessPolicy = "Access";
    /// The action is list, verify or export; each gives text of its own.
    host audit(action: &str, limit: i64) -> String = "Audit";
    call save_audit(text: &str) -> String = "SaveAudit";
    call save_fleet(text: &str) -> String = "SaveFleet";
    call open_fleet() -> String = "OpenFleet";
    /// Empty text gives the runners there as a fleet file.
    host plan_fleet(text: &str) -> Fleet = "PlanFleet";
    host apply_fleet(text: &str, account: &str, force: bool) -> Fleet = "ApplyFleet";
    call workflow_runs(account: &str, repository: &str, status: &str, count: i64) -> Vec<WorkflowRun> = "WorkflowRuns";
    call dispatch_workflow(account: &str, repository: &str, workflow: &str, branch: &str, inputs: &HashMap<String, String>) -> i64 = "DispatchWorkflow";
    /// The action is cancel, rerun or rerun-failed.
    call change_workflow_run(account: &str, repository: &str, run: i64, action: &str) -> Value = "ChangeWorkflowRun";
    /// Serves a runner of this computer while the app runs: 0 jobs means until stopped.
    call serve_runner(name: &str, account: &str, jobs: i64, scale: Option<&AutoScale>) -> HashMap<String, Serving> = "ServeRunner";
    call stop_serving(name: &str) -> Value = "StopServing";
    call serving() -> HashMap<String, Serving> = "Serving";
    host host_health(account: &str) -> Option<Health> = "HostHealth";
    host preflight(url: &str, workspace: &str) -> Vec<Check> = "Preflight";
    /// The window itself, as the three below.
    call open_url(url: &str) -> Value = "OpenURL";
    call copy_text(text: &str) -> Value = "CopyText";
    /// The window's own background, so resizing never shows the other theme's colour.
    call dark_window(dark: bool) -> Value = "DarkWindow";
    call quit() -> Value = "Quit";
}

/// Another computer may have a version that knows only the usual number of lines, so only more are asked for.
pub fn runner_logs(name: &str, lines: i64) -> Call<String> {
    host("RunnerLogs", if lines == 300 { json!([name]) } else { json!([name, lines]) })
}

/// Moves a runner to another user, which is created first with create.
pub fn change_runner_user(name: &str, user: &str, create: bool, force: bool, wait: &str) -> Call<RunnerRecord> {
    change(wait, "ChangeRunnerUser", json!([name, user, create, force]))
}

pub fn control_runner(name: &str, action: &str, force: bool, wait: &str) -> Call<Value> {
    change(wait, "ControlRunner", json!([name, action, force]))
}
pub fn repair_runner(name: &str, force: bool, wait: &str) -> Call<Value> {
    change(wait, "RepairRunner", json!([name, force]))
}
/// Deletes what jobs left in the work folder and says what that freed.
pub fn clean_runner(name: &str, force: bool, wait: &str) -> Call<String> {
    change(wait, "CleanRunner", json!([name, force]))
}
pub fn update_runner(name: &str, version: &str, rollback: bool, force: bool, wait: &str) -> Call<Value> {
    change(wait, "UpdateRunner", json!([name, version, rollback, force]))
}
/// The token is for a change that registers the runner again without an account.
pub fn reconfigure_runner(request: &RunnerRequest, account: &str, force: bool, token: &str, wait: &str) -> Call<RunnerRecord> {
    change(wait, "ReconfigureRunner", json!([request, account, force, token]))
}
pub fn bulk_runners(action: &str, names: &[String], force: bool, wait: &str) -> Call<Vec<HelperResult>> {
    change(wait, "BulkRunners", json!([action, names, force, ""]))
}

pub fn version_of(address: &str) -> Call<String> {
    on(address, "Version", json!([]))
}
pub fn runners_of(address: &str, account: &str) -> Call<Vec<LocalRunner>> {
    on(address, "LocalRunners", json!([account]))
}
pub fn runner_defaults_of(address: &str) -> Call<RunnerDefaults> {
    on(address, "RunnerDefaults", json!([]))
}
/// The version is the one the app there installs; without force, runners with a job are left unchanged.
pub fn update_runners_of(address: &str, names: &[String], force: bool) -> Call<Vec<HelperResult>> {
    on(address, "BulkRunners", json!(["update", names, force, ""]))
}
pub fn check_update_of(address: &str) -> Call<UpdateResult> {
    on(address, "CheckUpdate", json!([]))
}
pub fn install_update_of(address: &str, found: &UpdateResult) -> Call<UpdateResult> {
    let digest = found.artifact.as_ref().map_or("", |artifact| &artifact.sha256);
    on(address, "InstallUpdate", json!([found.version, found.source_commit, digest]))
}

pub fn open(url: &str) {
    let opened = open_url(url);
    crate::state::go(async move {
        let _ = opened.await;
    });
}

// Profiles and runner records from older versions can name a GitHub Enterprise host. They are kept under their
// original identity for export and local cleanup; nothing here contacts that host.
fn legacy_host(host: &str) -> bool {
    !host.is_empty() && host != "github.com"
}

impl Account {
    pub fn legacy(&self) -> bool {
        legacy_host(&self.host)
    }
    pub fn label(&self) -> String {
        if self.display_name.is_empty() { self.login.clone() } else { format!("{} ({})", self.display_name, self.login) }
    }
}

impl Target {
    pub fn legacy(&self) -> bool {
        legacy_host(&self.host) || self.scope == "enterprise"
    }
    /// The GitHub page where a runner's registration or removal token is copied.
    pub fn settings_url(&self) -> String {
        format!("https://github.com/{}{}/settings/actions/runners", if self.scope == "org" { "organizations/" } else { "" }, self.name)
    }
}

impl LocalRunner {
    pub fn name(&self) -> &str {
        &self.record.request.name
    }
    pub fn target(&self) -> &Target {
        &self.record.request.target
    }
    pub fn legacy(&self) -> bool {
        self.target().legacy()
    }
    /// Its saved record can't be read: only its name is known, so it can only be removed.
    pub fn damaged(&self) -> bool {
        self.target().host.is_empty()
    }
    /// Removed, but still listed for the work folder or user it kept.
    pub fn removed(&self) -> bool {
        let mut steps = self.record.steps.iter().filter(|step| step.name.starts_with("remove: ")).peekable();
        !self.record.installed && steps.peek().is_some() && steps.all(|step| step.status == "done" || step.status == "skipped")
    }
    pub fn job_unknown(&self) -> bool {
        self.problem.starts_with("Could not tell")
    }
    /// An action now could cancel a job: one runs, or the app can't tell.
    pub fn job_at_risk(&self) -> bool {
        self.service.busy || self.job_unknown()
    }
    /// GitHub answered that it doesn't have this runner any more. Matches find_remote in core.
    pub fn dropped_by_github(&self) -> bool {
        self.record.registered && !self.record.request.is_jit() && self.problem.contains("GitHub has no runner named")
    }
}

impl RunnerRequest {
    pub fn is_jit(&self) -> bool {
        self.jit.unwrap_or(false)
    }
    pub fn labels(&self) -> &[String] {
        self.labels.as_deref().unwrap_or_default()
    }
}

/// The app refused because a job started, or may have, after the list was read.
pub fn needs_force(error: &str) -> bool {
    error.contains("or force it")
}

/// The name a runner has after a rename that stopped once its files had moved.
pub fn renamed_to(error: &str) -> Option<String> {
    let (_, rest) = error.split_once(" is now named ")?;
    let (name, _) = rest.split_once(", but")?;
    (!name.is_empty() && !name.contains(char::is_whitespace)).then(|| name.into())
}

pub const MIGRATION_GUIDE: &str = "https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/migration.md";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read_as_go_and_rust_write_them() {
        let runners: Vec<LocalRunner> =
            decode(r#"[{"record":{"request":{"target":{"host":"github.com","scope":"repo","name":"o/r"},"name":"a","labels":null,"later":1},"steps":null},"github":null}]"#).unwrap();
        assert!(!runners[0].damaged() && runners[0].github.is_none() && !runners[0].removed());
        let sent = serde_json::to_value(&runners[0].record.request).unwrap();
        assert_eq!(sent["later"], 1, "what a newer version adds goes back unchanged");
        assert!(sent.get("labels").is_none());
        assert_eq!(decode::<Vec<String>>("null").unwrap(), Vec::<String>::new());
        assert!(decode::<Vec<String>>("<html>").unwrap_err().contains("can't be read"));
    }

    #[test]
    fn a_stopped_rename_names_the_runner() {
        assert_eq!(renamed_to("Stopped. old is now named new-1, but its service did not start").as_deref(), Some("new-1"));
        assert_eq!(renamed_to("old is now named two words, but"), None);
        assert_eq!(renamed_to("GitHub is offline"), None);
    }
}
