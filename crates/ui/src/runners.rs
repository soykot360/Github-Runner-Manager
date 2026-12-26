//! The runners of the chosen computer: their list, and one page about each.

use gloo::events::EventListener;
use yew::prelude::*;

use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::care::RegisterRunner;
use crate::dialogs::*;
use crate::overlay::*;
use crate::settings::RunnerSettings;
use crate::setup::{AddRunner, waiting_text};
use crate::shared::*;
use crate::state::*;
use crate::users::*;

/// Whether version a is newer than b.
pub fn newer(a: &str, b: &str) -> bool {
    let parts = |text: &str| text.split(|c: char| !c.is_ascii_digit()).filter_map(|part| part.parse::<u64>().ok()).collect::<Vec<_>>();
    parts(a) > parts(b)
}

/// A runner that updated itself reports its version to GitHub; the record here knows only updates made by this app.
pub fn installed_version(runner: &LocalRunner) -> String {
    let saved = &runner.record.runner_version;
    let reported = runner.github.as_ref().map_or("", |github| &github.version);
    if newer(reported, saved) { reported.into() } else { saved.clone() }
}

/// The version to offer, or nothing when the runner has it or a newer one.
pub fn update_for(runner: &LocalRunner, offered: &str) -> String {
    let installed = installed_version(runner);
    if runner.record.installed && !installed.is_empty() && newer(offered, &installed) { offered.into() } else { String::new() }
}

pub fn outdated<'a>(runners: &'a [LocalRunner], offered: &str) -> Vec<&'a LocalRunner> {
    runners.iter().filter(|runner| !update_for(runner, offered).is_empty()).collect()
}

fn labels_of(runner: &LocalRunner) -> String {
    let names: Vec<String> = match &runner.github {
        Some(github) => github.labels.iter().map(|label| label.name.clone()).collect(),
        None => ["self-hosted".to_owned()].into_iter().chain(runner.record.request.labels().iter().cloned()).collect(),
    };
    names.join(", ")
}

/// The chosen account has no access to the runner's repository or organization, as for one added with a registration
/// token. That says nothing about the runner. Matches the texts of AccessError in core.
fn hidden_from_account(runner: &LocalRunner) -> bool {
    let problem = &runner.problem;
    problem.starts_with("GitHub: ") && (problem.contains("missing or hidden from this credential") || problem.contains("policy prevents access"))
}

/// Why GitHub's side is unknown, in plain words. Matches the texts of AccessError in core and network errors; an older
/// version on another computer words the last ones differently.
pub fn known_reason(problem: &str) -> Option<&'static str> {
    const NETWORK: [&str; 9] = ["dial tcp", "no such host", "deadline exceeded", "timeout", "timed out", "connection re", "connection failed", "could not be reached", "error sending request"];
    let lower = problem.to_lowercase();
    if problem.contains("invalid, expired or revoked") {
        Some("The chosen GitHub account’s sign-in has expired or was revoked. Connect it again under Accounts.")
    } else if problem.contains("rate limited") {
        Some("GitHub is limiting requests from the chosen account for now. Try again in a few minutes.")
    } else if problem.contains("SAML SSO") {
        Some("The organization requires single sign-on. Authorize the chosen account’s token for it on GitHub.")
    } else if problem.contains("organization must approve") {
        Some("The organization has not approved the chosen account’s token yet. Ask one of its owners.")
    } else if NETWORK.iter().any(|text| lower.contains(text)) {
        Some("GitHub could not be reached. Check this computer’s internet connection.")
    } else {
        None
    }
}

/// One answer to "does this runner take jobs?", from the service here and what GitHub reports.
#[derive(Debug, PartialEq)]
struct Status {
    text: &'static str,
    color: &'static str,
    detail: String,
    attention: bool,
}

fn status_of(runner: &LocalRunner) -> Status {
    let (record, service) = (&runner.record, &runner.service);
    let status = |text, color, detail: String, attention| Status { text, color, detail, attention };
    let or = |problem: &str, text: &str| if problem.is_empty() { text.to_owned() } else { problem.to_owned() };
    if runner.damaged() {
        return status("Record damaged", "red", runner.problem.clone(), true);
    }
    if runner.removed() {
        return status("Removed", "gray", runner.problem.clone(), false);
    }
    let hidden = hidden_from_account(runner);
    let problem = if hidden { "" } else { runner.problem.as_str() };
    // Only GitHub's side is unknown then, such as while GitHub can't be reached.
    let unread = problem.starts_with("GitHub: ");
    let jit = record.request.is_jit();
    if jit && service.installed && !service.running && problem.is_empty() {
        return status("Just in time", "gray", "Serves jobs while ghrunner runner jit runs.".into(), false);
    }
    if (!record.registered && !jit) || !record.installed {
        return status("Not set up", "red", or(problem, "Setup did not finish."), true);
    }
    if !service.installed {
        return status("Service missing", "red", or(problem, "Repair installs its service again."), true);
    }
    if service.running && service.busy {
        return status("Running a job", "blue", problem.into(), !problem.is_empty());
    }
    if runner.dropped_by_github() {
        return status("Not on GitHub", "red", "GitHub no longer has this runner, so it gets no jobs. Register it again.".into(), true);
    }
    if !problem.is_empty() && !unread {
        return status("Needs attention", "red", problem.into(), true);
    }
    if !service.running {
        return status("Stopped", "gray", "Takes no jobs until you start it.".into(), false);
    }
    if unread {
        return status("Running", "green", known_reason(problem).map_or_else(|| format!("Its status on GitHub could not be read. {problem}"), Into::into), true);
    }
    if hidden {
        let detail = format!("Runs on this computer. Its status on GitHub is unknown: only an admin of {} can see it, and the chosen account isn’t one.", record.request.target.name);
        return status("Running", "green", detail, false);
    }
    match &runner.github {
        None => status("Running", "green", "Choose a GitHub account to see whether GitHub reaches it.".into(), false),
        Some(github) if github.status != "online" => status("Not connected", "red", "It runs here, but GitHub reports it offline.".into(), true),
        Some(_) => status("Ready", "green", "Waiting for jobs.".into(), false),
    }
}

fn runner_status(runner: &LocalRunner) -> Html {
    let Status { text, color, detail, attention } = status_of(runner);
    html! {
        <>
            { tag(color, text) }
            if !detail.is_empty() { <LongText class={if attention { "cell-detail cell-detail--warning" } else { "cell-detail" }}>{ detail }</LongText> }
            if runner.service.running && !runner.service.start_at_boot { <span class="cell-detail">{ "Doesn’t start at boot." }</span> }
        </>
    }
}

pub fn summary(runners: &[LocalRunner]) -> String {
    let states: Vec<Status> = runners.iter().map(status_of).collect();
    let attention = states.iter().filter(|state| state.attention).count();
    let with = |text: &str| states.iter().filter(|state| state.text == text).count();
    [
        (with("Running a job"), "running a job"),
        (with("Ready"), "ready"),
        (with("Running"), "running"),
        (with("Stopped"), "stopped"),
        (attention, if attention == 1 { "needs attention" } else { "need attention" }),
    ]
    .iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, text)| format!("{count} {text}"))
    .collect::<Vec<_>>()
    .join(" · ")
}

fn service_tag(runner: &LocalRunner) -> Html {
    match &runner.service {
        service if !service.installed => tag("red", "Not installed"),
        service if service.running && service.busy => tag("blue", "Running a job"),
        service if service.running => tag("green", "Running"),
        _ => tag("gray", "Stopped"),
    }
}

fn github_state(runner: &LocalRunner, account: &str) -> Html {
    if runner.legacy() {
        return tag("red", "Unsupported target");
    }
    if !runner.record.registered {
        return tag("gray", "Not registered");
    }
    match &runner.github {
        None => html! { <span class="cell-detail">{ if account.is_empty() { "Choose an account" } else { "Unknown" } }</span> },
        Some(github) if github.busy => tag("blue", "Busy"),
        Some(github) if github.status == "online" => tag("green", "Online"),
        Some(_) => tag("gray", "Offline"),
    }
}

#[derive(Properties, PartialEq)]
struct LogsViewProps {
    name: AttrValue,
    /// Reads again when this changes, and keeps the old text until then.
    turn: usize,
}

#[component]
fn LogsView(props: &LogsViewProps) -> Html {
    let text = use_d::<Option<String>>();
    let error = use_d::<String>();
    let copied = use_d::<bool>();
    use_live((props.name.clone(), props.turn), move |(name, _), live| {
        let asked = runner_logs(name);
        go(async move {
            match asked.await {
                _ if !live.on() => {}
                Ok(read) => {
                    error.quiet(String::new());
                    copied.quiet(false);
                    text.set(Some(read));
                }
                Err(failure) => error.set(failure),
            }
        });
    });
    let copy = move |_| {
        go(async move {
            match copy_text(&text.get().unwrap_or_default()).await {
                Ok(_) => copied.set(true),
                Err(failure) => error.set(failure),
            }
        });
    };
    html! {
        <>
            if text.get().is_none() && error.get().is_empty() { { loading(waiting_text()) } }
            <ErrorNotice error={error.get()} title="Couldn’t read logs" />
            if let Some(text) = text.get() {
                <p class="description">{ "Recent service and runner diagnostics. Tokens are removed." }</p>
                if !text.is_empty() {
                    <div class="toolbar"><Button size="sm" kind="tertiary" onclick={copy}>{ "Copy logs" }</Button><span role="status" class="cell-detail">{ if copied.get() { "Copied." } else { "" } }</span></div>
                }
                <pre class="log-view" tabindex="0">{ if text.is_empty() { "No log lines yet.".into() } else { text } }</pre>
            }
        </>
    }
}

/// How long a job took; nothing while it still runs, or when it was skipped.
fn took(milliseconds: f64) -> String {
    if milliseconds.is_nan() || milliseconds < 0.0 {
        return String::new();
    }
    let seconds = (milliseconds / 1000.0).round() as u64;
    match seconds {
        0..60 => format!("Took {seconds} s"),
        60..3600 => format!("Took {} min {} s", seconds / 60, seconds % 60),
        _ => format!("Took {} h {} min", seconds / 3600, seconds % 3600 / 60),
    }
}

#[derive(Properties, PartialEq)]
struct JobsViewProps {
    runner: LocalRunner,
    account: AttrValue,
    turn: usize,
}

#[component]
fn JobsView(props: &JobsViewProps) -> Html {
    let jobs = use_d::<Option<Vec<Job>>>();
    let error = use_d::<String>();
    let target = props.runner.target().name.clone();
    use_live((props.account.clone(), target.clone(), props.runner.name().to_owned(), props.runner.service.busy, props.turn), move |(account, target, name, ..), live| {
        let asked = runner_jobs(account, target, name);
        go(async move {
            match asked.await {
                _ if !live.on() => {}
                Ok(read) => {
                    error.quiet(String::new());
                    jobs.set(Some(read));
                }
                Err(failure) => error.set(failure),
            }
        });
    });
    let row = |job: &Job| {
        let name = if job.workflow_name.is_empty() { job.name.clone() } else { format!("{} · {}", job.workflow_name, job.name) };
        let (url, time) = (job.html_url.clone(), took(milliseconds(&job.completed_at) - milliseconds(&job.started_at)));
        html! {
            <tr key={job.id}>
                <td>
                    <LongText>if url.starts_with("https://github.com/") { <button type="button" class="link-button" title="Open on GitHub" onclick={move |_| open(&url)}>{ name }</button> } else { { name } }</LongText>
                    if !job.head_branch.is_empty() { <LongText class="cell-detail">{ job.head_branch.clone() }</LongText> }
                </td>
                <td>{ if job.conclusion.is_empty() { &job.status } else { &job.conclusion }.replace('_', " ") }</td>
                <td>{ if job.started_at.is_empty() { "–".into() } else { date_time(&job.started_at) } }if !time.is_empty() { <span class="cell-detail">{ time }</span> }</td>
            </tr>
        }
    };
    html! {
        <>
            if jobs.get().is_none() && error.get().is_empty() { { loading("Reading recent workflow runs…") } }
            <ErrorNotice error={error.get()} title="Couldn’t read jobs" />
            if let Some(jobs) = jobs.get() {
                if jobs.is_empty() {
                    <p>{ format!("No jobs ran on this runner in the latest workflow runs of {target}.") }</p>
                } else {
                    <div class="cds--data-table-content">
                        <table aria-label="Recent jobs" class="cds--data-table cds--data-table--sm">
                            <thead><tr>{ for ["Job", "Result", "Started"].map(head) }</tr></thead>
                            <tbody aria-live="polite">{ for jobs.iter().map(row) }</tbody>
                        </table>
                    </div>
                }
            }
        </>
    }
}

/// What to do with a runner: a verb of dialogs, or labels, register, resume, update, rollback, rename, user, remove, logs
/// or jobs. An update can name its version.
type Act = Callback<(&'static str, String)>;

#[derive(Properties, PartialEq)]
struct RunnerPageProps {
    runner: LocalRunner,
    all: Vec<LocalRunner>,
    os: AttrValue,
    refresh: Html,
    turn: usize,
    /// Other runners of the same user.
    others: Vec<String>,
    account: AttrValue,
    update: AttrValue,
    onaction: Act,
    onrenamed: Callback<(String, String)>,
}

fn facts(items: Vec<(&'static str, Html)>) -> Html {
    items.into_iter().map(|(title, text)| html! { <><dt>{ title }</dt><dd>{ text }</dd></> }).collect()
}

/// One place for everything about a runner: its state, jobs, logs, access and settings.
#[component]
fn RunnerPage(props: &RunnerPageProps) -> Html {
    let runner = &props.runner;
    let (record, service) = (&runner.record, &runner.service);
    let r = &record.request;
    let account = if hidden_from_account(runner) { AttrValue::default() } else { props.account.clone() }; // it can't act on this runner, so offer tokens instead
    let tab = use_d::<usize>();
    let logs = use_d::<usize>(); // reading logs asks for administrator authorization, so only on request
    let legacy = runner.legacy();
    let act = |kind: &'static str| {
        let onaction = props.onaction.clone();
        move |_: MouseEvent| onaction.emit((kind, String::new()))
    };
    let status = html! { <div class="runner-status" role="group" aria-label="Status">{ runner_status(runner) }</div> };
    let remove = |size: &'static str| html! { <Button {size} kind="danger--tertiary" onclick={act("remove")}>{ format!("Remove from {}…", here()) }</Button> };
    if runner.damaged() {
        return html! {
            <>
                { status }
                <p>{ "Only its name is known, so all the app can do is remove its service and files." }</p>
                <div class="toolbar">{ remove("md") }{ props.refresh.clone() }</div>
            </>
        };
    }
    let (update, onaction) = (props.update.to_string(), props.onaction.clone());
    let text = |text: String| Html::from(text);
    let overview = || {
        let scope = match r.target.scope.as_str() {
            "org" => "Organization",
            "repo" => "Repository",
            _ => "Enterprise",
        };
        let mut items = vec![
            ("Registered to", text(format!("{scope} {}{}", r.target.name, if legacy { format!(" on {}", r.target.host) } else { String::new() }))),
            ("Service", html! { <>{ service_tag(runner) }{ if service.start_at_boot { " Starts at boot" } else { " Doesn’t start at boot" } }</> }),
            ("On GitHub", html! { <>{ github_state(runner, &account) }if let Some(github) = &runner.github { { format!(" · runner ID {}", github.id) } }</> }),
            ("Labels", html! { <LongText>{ labels_of(runner) + if runner.github.is_some() { "" } else { " (as saved here)" } }</LongText> }),
        ];
        if !legacy && r.target.scope == "org" {
            items.push(("Runner group", text(r.group.clone().filter(|group| !group.is_empty()).unwrap_or_else(|| "Default".into()))));
        }
        let version = installed_version(runner);
        items.push(("Runner version", html! {
            <>
                { if version.is_empty() { "Unknown".into() } else { version } }
                if !props.update.is_empty() { { " " }{ tag("blue", format!("Update available: {}", props.update)) } }
                if !record.previous_runner_version.is_empty() { { format!(" · {} kept for rollback", record.previous_runner_version) } }
                if r.disable_update == Some(true) { { " · automatic updates off" } }
            </>
        }));
        items.push(("Kind", if r.ephemeral == Some(true) { "Ephemeral: takes one job, then unregisters" } else if r.is_jit() { "Just-in-time: serve jobs with ghrunner runner jit" } else { "Persistent" }.into()));
        let folder = r.workspace.clone().filter(|folder| !folder.is_empty()).unwrap_or_else(|| "Default".into()) + if record.workspace_created { " · created by setup" } else { "" };
        let folders: Vec<String> = r.folders.iter().flatten().map(|folder| format!("{} ({})", folder.path, if folder.access == "write" { "read and write" } else { "read only" })).collect();
        let list = |items: Vec<String>| html! { <ul class="name-list">{ for items.into_iter().map(|item| html! { <li key={item.clone()}>{ item }</li> }) }</ul> };
        let files = vec![
            ("Runs as", html! {
                <><strong>{ r.user.clone() }</strong>{ if record.user_created { " · created by setup " } else { " · existed before setup " } }
                    <button type="button" class="link-button" disabled={legacy || !record.installed} onclick={act("user")}>{ "Change user…" }</button></>
            }),
            ("Other runners of this user", if props.others.is_empty() { "None".into() } else { list(grouped(&props.others)) }),
            ("Work folder", text(folder)),
            ("Extra folders", if folders.is_empty() { "None".into() } else { list(folders) }),
        ];
        let mut access = vec![
            ("Profile", if r.profile.as_deref() == Some("standard") { "Standard" } else { "Restricted: no login, SSH, SFTP or sudo" }.into()),
            ("Docker", match (r.docker == Some(true), r.docker_rootful == Some(true)) {
                (false, _) => "No access",
                (true, true) => "Rootful (docker group): administrator-equivalent",
                (true, false) => "Rootless: its own daemon as the runner user",
            }.into()),
            ("Outbound network", if r.outbound.as_deref() == Some("web") { "Ports 53, 80 and 443 only; destinations aren’t filtered" } else { "Not limited" }.into()),
        ];
        if let Some(env) = &r.env {
            access.push(("Variables for jobs", html! { <LongText>{ env.keys().cloned().collect::<Vec<_>>().join(", ") }</LongText> }));
        }
        let limit = |value: Option<i64>, unit: f64, what: &str| value.filter(|value| *value != 0).map(|value| format!("{} {what}", value as f64 / unit));
        let limits: Vec<String> = [limit(r.cpu_percent, 100.0, "processors"), limit(r.memory_mb, 1024.0, "GiB of memory")].into_iter().flatten().collect();
        if !limits.is_empty() {
            access.push(("Limits", text(limits.join(" and "))));
        }
        html! {
            <div class="overview">
                { part("Registration and service", facts(items)) }
                { part("User and files", facts(files)) }
                { part("Access and limits", facts(access)) }
                { part("Security controls", html! { <>
                    <>{ for record.controls.iter().map(|item| html! {
                        <div key={item.name.clone()} class="details-row"><dt>{ item.name.clone() }</dt>
                            <dd><strong class={(item.available && !item.enforced).then_some("risk")}>{ if !item.available { "Not available" } else if item.enforced { "In force" } else { "Not in force" } }</strong>{ format!(" · {}", item.detail) }</dd></div>
                    }) }</>
                    if record.controls.is_empty() { <dt>{ "State" }</dt><dd>{ "Not checked yet. Repair the runner to check them." }</dd> }
                </> }) }
            </div>
        }
    };
    let jobs = || {
        if r.target.scope != "repo" || legacy {
            html! { <p>{ format!("GitHub lists recent jobs for repository runners only. This one serves {}.", r.target.name) }</p> }
        } else if account.is_empty() {
            html! { <p>{ "Choose a GitHub account in the bar at the top to read recent jobs." }</p> }
        } else {
            html! { <JobsView key={account.to_string()} runner={runner.clone()} account={account.clone()} turn={props.turn} /> }
        }
    };
    let read = logs.get();
    let boot = service.start_at_boot;
    let panels = vec![
        overview(),
        if tab.get() == 1 { jobs() } else { Html::default() },
        html! {
            <div class="stack">
                <div><Button size="sm" kind="tertiary" onclick={move |_| logs.change(|logs| *logs += 1)}>{ if read > 0 { "Read again" } else { "Read logs" } }</Button></div>
                // On this computer each read asks for authorization, so only the button reads again.
                if read > 0 {
                    <LogsView key={read} name={r.name.clone()} turn={if is_here() { 0 } else { props.turn }} />
                } else {
                    <p class="description">{ if is_here() { "Reading logs asks for administrator authorization." } else { "Logs are read as an administrator." } }</p>
                }
            </div>
        },
        html! {
            <>
                <RunnerSettings runner={runner.clone()} all={props.all.clone()} linux={props.os == "linux"} profile={account.clone()} onrenamed={props.onrenamed.clone()} />
                <section class="ops-panel" aria-label="Maintenance">
                    <h2 class="section-heading">{ "Maintenance" }</h2>
                    <div class="toolbar">
                        <Button size="sm" kind="tertiary" disabled={legacy && !record.registered} onclick={act(if record.registered { "repair" } else { "resume" })}>{ if record.registered { "Repair…" } else { "Finish setup…" } }</Button>
                        <Button size="sm" kind="tertiary" disabled={!service.installed && !boot} onclick={act(if boot { "disable" } else { "enable" })}>{ if boot { "Don’t start at boot…" } else { "Start at boot…" } }</Button>
                        <Button size="sm" kind="tertiary" disabled={legacy} onclick={act("rename")}>{ "Rename…" }</Button>
                        <Button size="sm" kind="tertiary" disabled={legacy || !record.installed} onclick={act("user")}>{ "Change user…" }</Button>
                        <Button size="sm" kind="tertiary" disabled={legacy || !record.registered || r.is_jit()} onclick={act("register")}>{ "Register again…" }</Button>
                        <Button size="sm" kind="tertiary" disabled={!record.workspace_created || !record.installed} onclick={act("clean")}>{ "Clean work folder…" }</Button>
                        <Button size="sm" kind="tertiary" disabled={!record.installed} onclick={act("update")}>{ "Change runner version…" }</Button>
                        if !record.previous_runner_version.is_empty() { <Button size="sm" kind="tertiary" onclick={act("rollback")}>{ format!("Roll back to {}…", record.previous_runner_version) }</Button> }
                    </div>
                    <p class="helper">{ format!("Last changed {}. {} {}", date_time(&record.updated), if record.registered { "Registered on GitHub." } else { "Not registered." }, if record.installed { "Service installed." } else { "Service not installed." }) }</p>
                    if !record.steps.is_empty() { { step_list(&record.steps, "Last setup or repair") } }
                    <h2 class="section-heading">{ "Remove" }</h2>
                    <p>{ format!("Stops the runner and deletes it from {}. You choose what happens to its user, work folder and GitHub registration.", here()) }</p>
                    { remove("sm") }
                </section>
            </>
        },
    ];
    html! {
        <>
            if legacy { { notice("warning", "Registered on a target this version doesn’t manage", "It keeps running and can be stopped, repaired or removed here. Unregister it on that host’s runner settings page.") } }
            { status }
            <div class="toolbar">
                if !record.registered && !runner.problem.is_empty() && !legacy { <Button size="md" onclick={act("resume")}>{ "Finish setup…" }</Button> }
                if runner.dropped_by_github() && !legacy { <Button size="md" onclick={act("register")}>{ "Register again…" }</Button> }
                if !update.is_empty() { <Button size="md" onclick={move |_| onaction.emit(("update", update.clone()))}>{ "Update runner…" }</Button> }
                if service.running { <Button size="md" kind="tertiary" onclick={act("stop")}>{ "Stop…" }</Button> } else { <Button size="md" kind="tertiary" disabled={!service.installed} onclick={act("start")}>{ "Start…" }</Button> }
                <Button size="md" kind="ghost" disabled={!service.installed} onclick={act("restart")}>{ "Restart…" }</Button>
                <Button size="md" kind="ghost" disabled={account.is_empty() || runner.github.is_none() || legacy} onclick={act("labels")}>{ "Edit labels" }</Button>
                { props.refresh.clone() }
            </div>
            <Tabs label="Runner details" titles={["Overview", "Jobs", "Logs", "Settings"].map(AttrValue::from).to_vec()} selected={tab.get()} onchange={move |index| tab.set(index)} {panels} />
        </>
    }
}

/// Each refresh asks GitHub about every runner, so the wait grows with the list: at most 1,200 lookups an hour.
fn refresh_delay(runners: usize, account: &str) -> u32 {
    if account.is_empty() { 30_000 } else { (runners as u32 * 3000).max(30_000) }
}

/// The bulk actions with a button of their own; the rest are under More.
const QUICK: [&str; 4] = ["start", "stop", "restart", "update"];

#[derive(Properties, PartialEq)]
pub struct LocalRunnersProps {
    pub profiles: Vec<Account>,
    pub profile: AttrValue,
    /// Asks for the Add dialog; true starts with pasting a token.
    pub add: Option<bool>,
    pub onconnect: Callback<()>,
    /// The runner whose page is shown, or nothing for the list.
    pub name: AttrValue,
    pub onopen: Callback<String>,
}

#[derive(Clone, Default, PartialEq)]
struct Action {
    kind: &'static str,
    runner: LocalRunner,
    target: String,
}

#[component]
pub fn LocalRunners(props: &LocalRunnersProps) -> Html {
    let items = use_d::<Option<Vec<LocalRunner>>>();
    let error = use_d::<String>();
    let said = use_d::<String>();
    let adding = use_d::<Option<bool>>();
    let action = use_d::<Option<Action>>();
    let defaults = use_d::<Option<RunnerDefaults>>();
    let request = use_d::<usize>();
    let filter = use_d::<String>();
    let paging = use_s(|| (1usize, 25usize));
    let updated = use_d::<String>();
    let selected = use_d::<Vec<String>>();
    let bulk = use_d::<Option<(&'static str, Vec<LocalRunner>)>>();
    let due = use_d::<bool>(); // a refresh that came up while the window was hidden
    let profile = props.profile.clone();
    let reload = move || request.change(|request| *request += 1);
    use_effect_with(props.add, move |add| {
        if add.is_some() {
            adding.set(*add);
        }
    });
    use_effect_with((), move |()| {
        let asked = runner_defaults();
        go(async move {
            if let Ok(read) = asked.await {
                defaults.set(Some(read));
            }
        });
        let shown = EventListener::new(&document(), "visibilitychange", move |_| {
            if due.get() && !document().hidden() {
                reload();
            }
        });
        move || drop(shown)
    });
    use_live((profile.clone(), request.get()), move |(profile, _), live| {
        due.quiet(false);
        let (asked, profile) = (local_runners(profile), profile.clone());
        go(async move {
            let answer = asked.await;
            if !live.on() {
                return;
            }
            match answer {
                Ok(read) => {
                    error.quiet(String::new());
                    updated.quiet(js_sys::Date::new_0().to_locale_time_string("default").into());
                    items.set(Some(read));
                }
                Err(failure) => error.set(failure),
            }
            let count = items.get().map_or(0, |items| items.len());
            after(refresh_delay(count, &profile), move || {
                if live.on() {
                    if document().hidden() { due.quiet(true) } else { reload() }
                }
            })
            .forget();
        });
    });
    use_after_change(Callback::from(move |()| reload()));

    let closed = move |label: &'static str| {
        move |(changed, detail): (bool, String)| {
            let runner = action.get().map(|action| action.runner.name().to_owned()).unwrap_or_default();
            action.set(None);
            if changed && !label.is_empty() {
                said.set(format!("{label}: {runner}{}", if detail.is_empty() { String::new() } else { format!(". {detail}.") }));
            }
        }
    };
    // Shows the new name at once; the page would say the runner is gone until the list is read again.
    let page_now = use_latest(props.name.to_string()); // the page now open, for changes that finish after leaving it
    let renamed = {
        let onopen = props.onopen.clone();
        move |from: &str, to: String, text: String| {
            items.quiet(items.get().map(|mut all| {
                if let Some(runner) = all.iter_mut().find(|item| item.name() == from) {
                    runner.record.request.name = to.clone();
                }
                all
            }));
            selected.quiet(toggled(&selected.get(), from, false));
            said.set(text);
            if page_now.get() == from {
                onopen.emit(to);
            }
        }
    };
    let act = move |runner: &LocalRunner, kind: &'static str, target: String| {
        said.quiet(String::new());
        action.set(Some(Action { kind, runner: runner.clone(), target }));
    };
    let change = move |kind: &'static str, runners: Vec<LocalRunner>| {
        said.quiet(String::new());
        bulk.set(Some((kind, runners)));
    };

    let all = items.get().unwrap_or_default();
    let known = items.get().is_some();
    let host = defaults.get().unwrap_or_default();
    let offered = host.runner_version.clone();
    let unsupported = defaults.get().is_some_and(|defaults| !defaults.supported);
    let name = props.name.to_string();
    let refresh = html! {
        <>
            <Button size="md" kind="ghost" icon={&RENEW} onclick={move |_| reload()}>{ "Refresh" }</Button>
            if !updated.get().is_empty() { <span class="cell-detail">{ format!("Updated {}", updated.get()) }</span> }
        </>
    };
    let messages = html! {
        <>
            <ErrorNotice error={error.get()} title={format!("Couldn’t read the runners on {}", here())} />
            if !error.get().is_empty() { <div><Button size="md" kind="tertiary" onclick={move |_| reload()}>{ "Try again" }</Button></div> }
            if !said.get().is_empty() { <p role="status" class="feedback">{ said.get() }</p> }
            if !known && error.get().is_empty() { { loading(format!("Reading runners on {}…", here())) } }
        </>
    };

    let row = |runner: &LocalRunner| {
        let (record, service, r) = (&runner.record, &runner.service, &runner.record.request);
        let (legacy, damaged, version, update) = (runner.legacy(), runner.damaged(), installed_version(runner), update_for(runner, &offered));
        let can_remote = !profile.is_empty() && runner.github.is_some() && !legacy;
        let on = |kind: &'static str| {
            let runner = runner.clone();
            move || act(&runner, kind, String::new())
        };
        let press = |kind: &'static str| {
            let on = on(kind);
            move |_: MouseEvent| on()
        };
        let opening = || {
            let (name, onopen) = (r.name.clone(), props.onopen.clone());
            move || onopen.emit(name.clone())
        };
        let boot = service.start_at_boot;
        let mut menu = vec![
            item("Open", opening()),
            item("Logs…", on("logs")).off(!record.installed),
            item("Recent jobs…", on("jobs")).off(!can_remote || r.target.scope != "repo"),
            Entry::Divider,
            if service.running { item("Stop…", on("stop")) } else { item("Start…", on("start")).off(!service.installed) },
            item("Restart…", on("restart")).off(!service.installed),
            item(if boot { "Don’t start at boot…" } else { "Start at boot…" }, on(if boot { "disable" } else { "enable" })).off(!service.installed && !boot),
            Entry::Divider,
            item("Edit labels", on("labels")).off(!can_remote),
            item("Rename…", on("rename")).off(legacy || damaged),
            item("Change user…", on("user")).off(legacy || damaged || !record.installed),
            item(if record.registered { "Repair…" } else { "Finish setup…" }, on(if record.registered { "repair" } else { "resume" })).off(!record.registered && (legacy || damaged)),
            item("Clean work folder…", on("clean")).off(!record.workspace_created || !record.installed),
            item("Change runner version…", on("update")).off(!record.installed),
        ];
        if !record.previous_runner_version.is_empty() {
            menu.push(item(format!("Roll back to {}…", record.previous_runner_version), on("rollback")));
        }
        menu.extend([Entry::Divider, item("Remove…", on("remove")).danger()]);
        let (of, to, picked, open_page) = (runner.clone(), update.clone(), r.name.clone(), opening());
        let up_to_date = update.is_empty();
        let sharing = all.iter().filter(|other| other.record.request.user == r.user && other.name() != r.name).count();
        html! {
            <tr key={r.name.clone()}>
                <td class="cds--table-column-checkbox" aria-live="off">
                    <RowBox id={format!("select-{}", r.name)} name={format!("select-{}", r.name)} label={format!("Select {}", r.name)} checked={selected.get().contains(&r.name)} onchange={move |on| selected.set(toggled(&selected.get(), &picked, on))} />
                </td>
                <td>
                    <button type="button" id={format!("runner-{}", r.name)} class="link-button runner-name" onclick={move |_| open_page()}>{ r.name.clone() }</button>
                    <span class="cell-detail cell-detail--clamped" title={r.target.name.clone()}>{ if legacy { format!("{}/{}", r.target.host, r.target.name) } else { r.target.name.clone() } }</span>
                    <span class="cell-detail user-note">{ format!("Runs as {}", r.user) }</span>
                    if legacy { <button type="button" class="link-button cell-detail" onclick={|_| open(MIGRATION_GUIDE)}>{ "How to migrate this runner" }</button> }
                </td>
                <td class="status-cell">{ runner_status(runner) }</td>
                <td class="short-cell">{ if version.is_empty() { "Unknown".into() } else { version } }if !up_to_date { <span class="cell-detail cell-detail--warning">{ format!("Update available: {update}") }</span> }</td>
                <td class="labels-cell"><LongText class="cell-detail">{ labels_of(runner) }</LongText></td>
                <td class="setup-cell">{ r.user.clone() }
                    if sharing > 0 { <span class="cell-detail">{ format!("Shared with {}", count_of(sharing, "other runner")) }</span> }
                    <span class="cell-detail">{ format!("{} · {}",
                    if r.docker != Some(true) { "No Docker" } else if r.docker_rootful == Some(true) { "Rootful Docker" } else { "Rootless Docker" }, if boot { "starts at boot" } else { "doesn’t start at boot" }) }</span></td>
                <td class="actions-cell"><div class="toolbar" role="group" aria-label={format!("Actions for {}", r.name)}>
                    if !record.registered && !runner.problem.is_empty() && !legacy && !damaged { <Button size="sm" kind="tertiary" onclick={press("resume")}>{ "Finish setup…" }</Button> }
                    if runner.dropped_by_github() && !legacy { <Button size="sm" kind="tertiary" onclick={press("register")}>{ "Register again…" }</Button> }
                    if !up_to_date { <Button size="sm" kind="tertiary" onclick={move |_| act(&of, "update", to.clone())}>{ "Update…" }</Button> }
                    if record.registered && !service.installed { <Button size="sm" kind="tertiary" onclick={press("repair")}>{ "Repair…" }</Button> }
                    if up_to_date && record.registered && !r.is_jit() && service.installed && !service.running { <Button size="sm" kind="tertiary" onclick={press("start")}>{ "Start…" }</Button> }
                    if up_to_date && service.running { <Button size="sm" kind="ghost" onclick={press("stop")}>{ "Stop…" }</Button> }
                    <MenuButton label="Actions" about={format!("runner-{}", r.name)} items={menu} />
                </div></td>
            </tr>
        }
    };
    let table = || {
        let wanted = filter.get().trim().to_lowercase();
        let shown: Vec<&LocalRunner> = all.iter().filter(|runner| format!("{} {}", runner.name(), runner.target().name).to_lowercase().contains(&wanted)).collect();
        let (page, size) = paging.get();
        let page = page.min(shown.len().div_ceil(size).max(1));
        let visible: Vec<&LocalRunner> = shown.iter().skip((page - 1) * size).take(size).copied().collect();
        let names: Vec<String> = visible.iter().map(|runner| runner.name().to_owned()).collect();
        let picked = names.iter().filter(|name| selected.get().contains(name)).count();
        let chosen: Vec<LocalRunner> = all.iter().filter(|runner| selected.get().iter().any(|name| name == runner.name())).cloned().collect();
        let none = chosen.is_empty();
        let on = |kind: &'static str| {
            let chosen = chosen.clone();
            move || change(kind, chosen.clone())
        };
        let mut more: Vec<Entry> = VERBS.iter().filter(|verb| !QUICK.contains(&verb.name)).map(|verb| item(format!("{}…", verb.several), on(verb.name))).collect();
        more.extend([item("Edit labels…", on("labels")).off(profile.is_empty()), Entry::Divider, item("Remove…", on("remove")).danger()]);
        let every = !names.is_empty() && picked == names.len();
        let toggle_page = {
            let names = names.clone();
            move |_| {
                let mut kept: Vec<String> = selected.get().into_iter().filter(|name| !names.contains(name)).collect();
                if !every {
                    kept.extend(names.iter().cloned());
                }
                selected.set(kept);
            }
        };
        let toolbar = html! {
            <>
                { table_toolbar("runners table toolbar", html! { <TableSearch label="Search runners" value={filter.get()} onchange={move |text| { paging.quiet((1, paging.get().1)); filter.set(text); }} /> }) }
                <div class="toolbar bulk-bar" role="group" aria-label="Change selected runners">
                    <span class="helper">{ if none { "Select runners to change them together:".into() } else { format!("{} selected:", chosen.len()) } }</span>
                    { for QUICK.iter().map(|kind| { let on = on(kind); html! { <Button key={*kind} size="sm" kind="ghost" disabled={none} onclick={move |_| on()}>{ format!("{}…", bulk_title(kind)) }</Button> } }) }
                    <MenuButton label="More" disabled={none} items={more} />
                </div>
            </>
        };
        let heads = html! {
            <>
                <th aria-live="off" scope="col" class="cds--table-column-checkbox">
                    <RowBox id="select-page" name="select-page" label="Select all runners on this page" disabled={names.is_empty()} checked={every} some={picked > 0 && !every} onchange={toggle_page} />
                </th>
                { head("Runner") }{ head("Status") }{ head("Version") }{ head_in("labels-cell", "Labels") }{ head_in("setup-cell", "Runs as") }{ head("Actions") }
            </>
        };
        html! {
            <TableContainer title={format!("Runners on {}", here())} description={summary(&all)} {toolbar} head={heads}
                footer={if shown.len() > 25 { html! { <Pagination {page} {size} sizes={vec![25, 50, 100]} total={shown.len()} onchange={move |next| paging.set(next)} /> } } else { Html::default() }}>
                if shown.is_empty() { <tr><td colspan="7">{ "No runners match the search." }</td></tr> }
                <>{ for visible.into_iter().map(row) }</>
            </TableContainer>
        }
    };
    let list = || {
        let old: Vec<LocalRunner> = outdated(&all, &offered).into_iter().cloned().collect();
        let (empty, count, onconnect) = (known && all.is_empty(), old.len(), props.onconnect.clone());
        html! {
            <>
                <div class="toolbar">
                    if !empty { <Button size="md" icon={&ADD} disabled={unsupported} onclick={move |_| adding.set(Some(false))}>{ "Add runner" }</Button> }
                    if count > 0 { <Button size="md" kind="tertiary" onclick={move |_| change("update", old.clone())}>{ format!("Update all ({count})…") }</Button> }
                    { refresh.clone() }
                </div>
                if unsupported { { notice("info", format!("Setup isn’t available on {}", here()), host.reason.clone()) } }
                { messages.clone() }
                if empty {
                    <EmptyState title={format!("No runners on {} yet", here())}>
                        <p>{ format!("A runner registers with a repository or organization on github.com and runs its jobs on {}, as a service under its own restricted user.", here()) }</p>
                        <ul class="plain-list">
                            <li><strong>{ "Add runner with a token" }</strong>{ ": copy a one-hour registration token from the runner settings page on GitHub. No account is saved." }</li>
                            <li><strong>{ "Connect GitHub account" }</strong>{ ": pick targets from a list, and manage labels, groups and removal from here." }</li>
                        </ul>
                        <div class="toolbar">
                            <Button size="md" icon={&ADD} disabled={unsupported} onclick={move |_| adding.set(Some(true))}>{ "Add runner with a token" }</Button>
                            if props.profiles.is_empty() { <Button size="md" kind="tertiary" onclick={move |_| onconnect.emit(())}>{ "Connect GitHub account" }</Button> }
                        </div>
                    </EmptyState>
                }
                if known && !empty { { table() }<UsersTable all={all.clone()} /> }
            </>
        }
    };
    let page = || {
        let Some(runner) = all.iter().find(|item| item.name() == name) else {
            let onopen = props.onopen.clone();
            return html! {
                if known {
                    <EmptyState title={format!("This runner isn’t on {}", here())}>
                        <p>{ "It may have been removed." }</p>
                        <div class="toolbar"><Button size="md" kind="tertiary" onclick={move |_| onopen.emit(String::new())}>{ "Show all runners" }</Button></div>
                    </EmptyState>
                }
            };
        };
        let user = &runner.record.request.user;
        let others: Vec<String> = all.iter().filter(|item| item.record.request.user == *user && item.name() != name).map(|item| item.name().to_owned()).collect();
        let (of, from, renamed) = (runner.clone(), name.clone(), renamed.clone());
        html! {
            <RunnerPage key={name.clone()} runner={runner.clone()} all={all.clone()} os={host.os.clone()} refresh={refresh.clone()} turn={request.get()} {others} account={profile.clone()} update={update_for(runner, &offered)}
                onaction={move |(kind, target)| act(&of, kind, target)} onrenamed={move |(to, text)| renamed(&from, to, text)} />
        }
    };
    let bulk_dialog = |(kind, chosen): (&'static str, Vec<LocalRunner>)| {
        let done = move |changed: bool| {
            if changed {
                selected.quiet(Vec::new());
            }
            bulk.set(None);
        };
        // What the list says now, so a runner that started a job since shows it. Removed ones leave the list while the rest are removed.
        let current: Vec<LocalRunner> = all.iter().filter(|runner| chosen.iter().any(|other| other.name() == runner.name())).cloned().collect();
        match kind {
            "remove" => html! { <BulkRemove runners={chosen} account={profile.clone()} onclose={done} /> },
            "labels" => {
                let (can, cannot): (Vec<&LocalRunner>, Vec<&LocalRunner>) = current.iter().partition(|runner| runner.github.is_some() && !runner.legacy());
                let targets: Vec<LabelTarget> = can.iter().filter_map(|runner| {
                    let (github, target) = (runner.github.as_ref()?, runner.target());
                    Some(LabelTarget { id: github.id.to_string(), name: runner.name().into(), scope: target.scope.clone(), target: target.name.clone(), labels: github.labels.clone() })
                }).collect();
                html! { <BulkLabels runners={targets} skipped={cannot.iter().map(|runner| runner.name().to_owned()).collect::<Vec<_>>()} account={profile.clone()} onclose={done} /> }
            }
            _ => html! { <BulkRunners runners={current} action={kind} version={offered.clone()} onclose={done} /> },
        }
    };
    let dialog = |Action { kind, runner, target }: Action| {
        let of = runner.name().to_owned();
        let able = if hidden_from_account(&runner) { AttrValue::default() } else { profile.clone() };
        let plain = move |label: &'static str| {
            let closed = closed(label);
            move |changed: bool| closed((changed, String::new()))
        };
        match kind {
            "logs" | "jobs" => html! {
                <Dialog passive=true scrolling=true heading={format!("{} of {of}{}", if kind == "logs" { "Logs" } else { "Recent jobs" }, on_computer())} onclose={move |()| action.set(None)}>
                    <div class="stack">if kind == "logs" { <LogsView name={of.clone()} turn={0} /> } else { <JobsView {runner} account={profile.clone()} turn={request.get()} /> }</div>
                </Dialog>
            },
            "remove" => {
                let (onopen, on_page) = (props.onopen.clone(), !name.is_empty());
                let onclose = move |(_, removed): (bool, bool)| {
                    action.set(None);
                    if removed && on_page {
                        onopen.emit(String::new());
                    }
                };
                html! { <RemoveRunner {runner} profiles={props.profiles.clone()} {onclose} /> }
            }
            "rename" => {
                let renamed = renamed.clone();
                let onclose = move |(to, problem): (Option<String>, String)| {
                    action.set(None);
                    if let Some(to) = to.filter(|to| *to != of) {
                        let text = if problem.is_empty() { format!("Renamed {of} to {to}.") } else { problem };
                        renamed(&of, to, text);
                    }
                };
                html! { <RenameRunner {runner} account={able} {onclose} /> }
            }
            "register" => html! { <RegisterRunner {runner} account={able} onclose={move |(done, changed): (bool, bool)| closed(if done { "Registered again" } else { "" })((done || changed, String::new()))} /> },
            "labels" => html! { <EditLabels {runner} account={profile.clone()} onclose={move |()| action.set(None)} /> },
            "resume" => html! { <AddRunner profiles={props.profiles.clone()} active={profile.clone()} initial={Some(runner.record.request)} all={all.iter().filter(|other| other.name() != of).cloned().collect::<Vec<_>>()} onclose={plain("")} /> },
            "user" => html! { <ChangeUser {runner} all={all.clone()} onclose={plain("User changed")} /> },
            "update" => html! { <RunnerVersion key="update" {runner} {target} onclose={plain("Updated")} /> },
            "rollback" => html! { <RunnerVersion key="rollback" {runner} rollback=true onclose={plain("Rolled back")} /> },
            _ => html! { <ControlRunner {runner} verb={kind} onclose={closed(verb(kind).map_or("", |verb| verb.done))} /> },
        }
    };
    html! {
        <section class="stack" aria-label={if name.is_empty() { format!("Runners on {}", here()) } else { format!("Runner {name}") }}>
            if name.is_empty() { { list() } } else { { messages.clone() }{ page() } }
            if let Some(token) = adding.get().filter(|_| !unsupported) { <AddRunner profiles={props.profiles.clone()} active={profile.clone()} {token} all={all.clone()} onclose={move |_| adding.set(None)} /> }
            { bulk.get().map(bulk_dialog).unwrap_or_default() }
            { action.get().map(dialog).unwrap_or_default() }
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runner() -> LocalRunner {
        let mut runner = LocalRunner::default();
        runner.record.request.target = Target { host: "github.com".into(), scope: "repo".into(), name: "o/r".into() };
        (runner.record.registered, runner.record.installed) = (true, true);
        runner.service = Service { installed: true, running: true, start_at_boot: true, busy: false };
        runner
    }

    #[test]
    fn versions_are_compared_by_number() {
        assert!(newer("2.340.0", "2.339.10") && newer("2.339.10", "2.339.9") && newer("2.1.0", ""));
        assert!(!newer("2.339.1", "2.339.1") && !newer("", "2.1.0"));
        let mut old = runner();
        assert_eq!(update_for(&old, "2.340.0"), "", "an unknown version offers nothing");
        old.record.runner_version = "2.339.1".into();
        assert_eq!(update_for(&old, "2.340.0"), "2.340.0");
        old.github = Some(RunnerDetails { version: "2.340.0".into(), ..Default::default() });
        assert_eq!((update_for(&old, "2.340.0"), installed_version(&old)), (String::new(), "2.340.0".into()));
    }

    #[test]
    fn one_status_says_whether_it_takes_jobs() {
        let with = |change: fn(&mut LocalRunner)| {
            let mut runner = runner();
            change(&mut runner);
            let status = status_of(&runner);
            (status.text, status.attention)
        };
        let online = |status: &str| Some(RunnerDetails { status: status.into(), ..Default::default() });
        assert_eq!(status_of(&LocalRunner { github: online("online"), ..runner() }).text, "Ready");
        assert_eq!(status_of(&LocalRunner { github: online("offline"), ..runner() }).text, "Not connected");
        assert_eq!(with(|_| {}), ("Running", false));
        assert_eq!(with(|runner| runner.service.busy = true), ("Running a job", false));
        assert_eq!(with(|runner| runner.service.running = false), ("Stopped", false));
        assert_eq!(with(|runner| runner.service.installed = false), ("Service missing", true));
        assert_eq!(with(|runner| runner.record.registered = false), ("Not set up", true));
        assert_eq!(with(|runner| runner.problem = "GitHub has no runner named a".into()), ("Not on GitHub", true));
        assert_eq!(with(|runner| runner.problem = "GitHub: resource is missing or hidden from this credential".into()), ("Running", false));
        assert_eq!(with(|runner| runner.problem = "GitHub: GitHub connection failed".into()), ("Running", true));
        assert_eq!(with(|runner| runner.record.request.target = Target::default()), ("Record damaged", true));
        assert_eq!(summary(&[runner(), LocalRunner { github: online("offline"), ..runner() }]), "1 running · 1 needs attention");
    }

    #[test]
    fn times_and_waits_are_short() {
        assert_eq!([took(59_400.0), took(61_000.0), took(3_720_000.0), took(f64::NAN), took(-1.0)], ["Took 59 s", "Took 1 min 1 s", "Took 1 h 2 min", "", ""]);
        assert_eq!([refresh_delay(100, ""), refresh_delay(5, "a"), refresh_delay(100, "a")], [30_000, 30_000, 300_000]);
    }
}
