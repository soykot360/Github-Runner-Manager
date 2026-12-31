//! The runners of the chosen computer: their list, and one page about each.

use gloo::events::EventListener;
use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::care::{RegisterRunner, outbound_text};
use crate::dialogs::*;
use crate::overlay::*;
use crate::settings::{RunnerSettings, copies_of};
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

pub fn labels_of(runner: &LocalRunner) -> String {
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
        Some(t("The chosen GitHub account’s sign-in has expired or was revoked. Connect it again under Accounts."))
    } else if problem.contains("rate limited") {
        Some(t("GitHub is limiting requests from the chosen account for now. Try again in a few minutes."))
    } else if problem.contains("SAML SSO") {
        Some(t("The organization requires single sign-on. Authorize the chosen account’s token for it on GitHub."))
    } else if problem.contains("organization must approve") {
        Some(t("The organization has not approved the chosen account’s token yet. Ask one of its owners."))
    } else if NETWORK.iter().any(|text| lower.contains(text)) {
        Some(t("GitHub could not be reached. Check this computer’s internet connection."))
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
        return status(t("Record damaged"), "red", runner.problem.clone(), true);
    }
    if runner.removed() {
        return status(t("Removed"), "gray", runner.problem.clone(), false);
    }
    let hidden = hidden_from_account(runner);
    let problem = if hidden { "" } else { runner.problem.as_str() };
    // Only GitHub's side is unknown then, such as while GitHub can't be reached.
    let unread = problem.starts_with("GitHub: ");
    let jit = record.request.is_jit();
    if jit && service.installed && !service.running && problem.is_empty() {
        return status(t("Just in time"), "gray", t("Serves jobs while the app or ghrunner runner jit serves it.").into(), false);
    }
    if (!record.registered && !jit) || !record.installed {
        return status(t("Not set up"), "red", or(problem, t("Setup did not finish.")), true);
    }
    if !service.installed {
        return status(t("Service missing"), "red", or(problem, t("Repair installs its service again.")), true);
    }
    if service.running && service.busy {
        return status(t("Running a job"), "blue", problem.into(), !problem.is_empty());
    }
    if runner.dropped_by_github() {
        return status(t("Not on GitHub"), "red", t("GitHub no longer has this runner, so it gets no jobs. Register it again.").into(), true);
    }
    if !problem.is_empty() && !unread {
        return status(t("Needs attention"), "red", problem.into(), true);
    }
    if !service.running {
        return status(t("Stopped"), "gray", t("Takes no jobs until you start it.").into(), false);
    }
    if unread {
        return status(t("Running"), "green", known_reason(problem).map_or_else(|| tr!("Its status on GitHub could not be read. {0}", problem), Into::into), true);
    }
    if hidden {
        let detail = tr!("Runs on this computer. Its status on GitHub is unknown: only an admin of {0} can see it, and the chosen account isn’t one.", record.request.target.name);
        return status(t("Running"), "green", detail, false);
    }
    match &runner.github {
        None => status(t("Running"), "green", t("Choose a GitHub account to see whether GitHub reaches it.").into(), false),
        Some(github) if github.status != "online" => status(t("Not connected"), "red", t("It runs here, but GitHub reports it offline.").into(), true),
        Some(_) => status(t("Ready"), "green", t("Waiting for jobs.").into(), false),
    }
}

pub fn runner_status(runner: &LocalRunner) -> Html {
    let Status { text, color, detail, attention } = status_of(runner);
    html! {
        <>
            { tag(color, text) }
            if !detail.is_empty() { <LongText class={if attention { "cell-detail cell-detail--warning" } else { "cell-detail" }}>{ detail }</LongText> }
            if runner.service.running && !runner.service.start_at_boot { <span class="cell-detail">{ t("Doesn’t start at boot.") }</span> }
        </>
    }
}

/// The choices above the list, by what the status says.
pub const STATES: [(&str, &str); 6] = [("", "All statuses"), ("busy", "Running a job"), ("running", "Ready or running"), ("stopped", "Stopped"), ("attention", "Needs attention"), ("update", "Update available")];

pub fn in_state(runner: &LocalRunner, state: &str, outdated: bool) -> bool {
    let Status { text, attention, .. } = status_of(runner);
    match state {
        "busy" => text == t("Running a job"),
        "running" => [t("Ready"), t("Running")].contains(&text),
        "stopped" => [t("Stopped"), t("Just in time")].contains(&text),
        "attention" => attention,
        "update" => outdated,
        _ => true,
    }
}

pub fn summary(runners: &[LocalRunner]) -> String {
    let states: Vec<Status> = runners.iter().map(status_of).collect();
    let attention = states.iter().filter(|state| state.attention).count();
    let with = |text: &str| states.iter().filter(|state| state.text == text).count();
    [
        (with(t("Running a job")), t("running a job")),
        (with(t("Ready")), t("ready")),
        (with(t("Running")), t("running")),
        (with(t("Stopped")), t("stopped")),
        (attention, if attention == 1 { t("needs attention") } else { t("need attention") }),
    ]
    .iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, text)| format!("{count} {text}"))
    .collect::<Vec<_>>()
    .join(" · ")
}

fn service_tag(runner: &LocalRunner) -> Html {
    match &runner.service {
        service if !service.installed => tag("red", t("Not installed")),
        service if service.running && service.busy => tag("blue", t("Running a job")),
        service if service.running => tag("green", t("Running")),
        _ => tag("gray", t("Stopped")),
    }
}

fn github_state(runner: &LocalRunner, account: &str) -> Html {
    if runner.legacy() {
        return tag("red", t("Unsupported target"));
    }
    if !runner.record.registered {
        return tag("gray", t("Not registered"));
    }
    match &runner.github {
        None => html! { <span class="cell-detail">{ if account.is_empty() { t("Choose an account") } else { t("Unknown") } }</span> },
        Some(github) if github.busy => tag("blue", t("Busy")),
        Some(github) if github.status == "online" => tag("green", t("Online")),
        Some(_) => tag("gray", t("Offline")),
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
    let filter = use_d::<String>();
    let saved = use_d::<String>();
    let lines = use_s(|| 300i64);
    use_live((props.name.clone(), props.turn, lines.get()), move |(name, _, lines), live| {
        let asked = runner_logs(name, *lines);
        go(async move {
            match asked.await {
                _ if !live.on() => {}
                Ok(read) => {
                    error.quiet(String::new());
                    copied.quiet(false);
                    saved.quiet(String::new());
                    text.set(Some(read));
                }
                Err(failure) => error.set(failure),
            }
        });
    });
    let copy = move |_| {
        go(async move {
            match copy_text(&lines_with(&text.get().unwrap_or_default(), &filter.get())).await {
                Ok(_) => copied.set(true),
                Err(failure) => error.set(failure),
            }
        });
    };
    let save = move |_| {
        go(async move {
            match save_log(&lines_with(&text.get().unwrap_or_default(), &filter.get())).await {
                Ok(path) if path.is_empty() => {}
                Ok(path) => {
                    copied.quiet(false);
                    saved.set(tr!("Saved to {0}.", path));
                }
                Err(failure) => error.set(failure),
            }
        });
    };
    html! {
        <>
            if text.get().is_none() && error.get().is_empty() { { loading(waiting_text()) } }
            <ErrorNotice error={error.get()} title={t("Couldn’t read logs")} />
            if let Some(text) = text.get() {
                <p class="description">{ t("Recent service and runner diagnostics. Tokens are removed.") }</p>
                if !text.is_empty() {
                    { table_toolbar("logs toolbar", html! { <>
                        <TableSearch label={t("Show lines with")} value={filter.get()} onchange={move |wanted| { copied.quiet(false); saved.quiet(String::new()); filter.set(wanted); }} />
                        { table_filter("log-lines", t("How many lines to read"), lines.get().to_string(), [300, 1000, 2000].map(|count| choice(count.to_string(), tr!("Last {0} lines", count))).into(), move |count| lines.set(count.parse().unwrap_or(300))) }
                    </> }) }
                    <div class="toolbar"><Button size="sm" kind="tertiary" onclick={copy}>{ if filter.get().trim().is_empty() { t("Copy logs") } else { t("Copy these lines") } }</Button>
                        <Button size="sm" kind="tertiary" onclick={save}>{ t("Save to a file…") }</Button><span role="status" class="cell-detail">{ if copied.get() { t("Copied.").into() } else { saved.get() } }</span></div>
                }
                <pre class="log-view" tabindex="0">{ if text.is_empty() { t("No log lines yet.").into() } else { Some(lines_with(&text, &filter.get())).filter(|lines| !lines.is_empty()).unwrap_or_else(|| t("No lines match.").into()) } }</pre>
            }
        </>
    }
}

fn lines_with(text: &str, wanted: &str) -> String {
    if wanted.trim().is_empty() {
        return text.to_owned();
    }
    text.lines().filter(|line| matches(line, wanted)).collect::<Vec<_>>().join("\n")
}

/// How long a job took; nothing while it still runs, or when it was skipped.
fn took(milliseconds: f64) -> String {
    if milliseconds.is_nan() || milliseconds < 0.0 {
        return String::new();
    }
    let seconds = (milliseconds / 1000.0).round() as u64;
    match seconds {
        0..60 => tr!("Took {0} s", seconds),
        60..3600 => tr!("Took {0} min {1} s", seconds / 60, seconds % 60),
        _ => tr!("Took {0} h {1} min", seconds / 3600, seconds % 3600 / 60),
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
    let filter = use_d::<String>();
    let result = use_d::<String>();
    let (scope, target) = (props.runner.target().scope.clone(), props.runner.target().name.clone());
    let runs = use_s(|| 10i64);
    let reading = use_d::<bool>();
    // A deep read or one over many repositories takes many requests, so it is not repeated with every refresh.
    let turn = if runs.get() == 10 && scope == "repo" { props.turn } else { 0 };
    use_live((props.account.clone(), scope.clone(), target.clone(), props.runner.name().to_owned(), props.runner.service.busy, turn, runs.get()), move |(account, scope, target, name, _, _, runs), live| {
        reading.set(true);
        let asked = runner_jobs(account, scope, target, name, *runs);
        go(async move {
            let answer = asked.await;
            if !live.on() {
                return;
            }
            reading.quiet(false);
            match answer {
                Ok(read) => {
                    error.quiet(String::new());
                    jobs.set(Some(read));
                }
                Err(failure) => error.set(failure),
            }
        });
    });
    let title = |job: &Job| if job.workflow_name.is_empty() { job.name.clone() } else { format!("{} · {}", job.workflow_name, job.name) };
    let ended = |job: &Job| if job.conclusion.is_empty() { &job.status } else { &job.conclusion }.replace('_', " ");
    let organization = scope == "org";
    // The page of a job is https://github.com/OWNER/REPOSITORY/actions/...
    let place = |job: &Job| if organization { job.html_url.split('/').skip(3).take(2).collect::<Vec<_>>().join("/") } else { String::new() };
    let row = |job: &Job| {
        let place = place(job);
        let name = title(job);
        let (url, time) = (job.html_url.clone(), took(milliseconds(&job.completed_at) - milliseconds(&job.started_at)));
        html! {
            <tr key={job.id}>
                <td>
                    <LongText>if url.starts_with("https://github.com/") { <button type="button" class="link-button" title={t("Open on GitHub")} onclick={move |_| open(&url)}>{ name }</button> } else { { name } }</LongText>
                    if !place.is_empty() { <LongText class="cell-detail">{ place }</LongText> }
                    if !job.head_branch.is_empty() { <LongText class="cell-detail">{ job.head_branch.clone() }</LongText> }
                </td>
                <td>{ ended(job) }</td>
                <td>{ if job.started_at.is_empty() { "–".into() } else { date_time(&job.started_at) } }if !time.is_empty() { <span class="cell-detail">{ time }</span> }</td>
            </tr>
        }
    };
    // The chosen result stays in the list also when a newer read no longer has it.
    let results = |jobs: &[Job]| {
        let mut found: Vec<String> = jobs.iter().map(ended).chain([result.get()]).filter(|text| !text.is_empty()).collect();
        found.sort();
        found.dedup();
        [choice("", t("All results"))].into_iter().chain(found.into_iter().map(|text| choice(text.clone(), text))).collect()
    };
    let wanted = |job: &Job| matches(&format!("{} {} {}", title(job), job.head_branch, place(job)), &filter.get()) && (result.get().is_empty() || ended(job) == result.get());
    html! {
        <>
            if jobs.get().is_none() && error.get().is_empty() { { loading(t("Reading recent workflow runs…")) } }
            <ErrorNotice error={error.get()} title={t("Couldn’t read jobs")} />
            if let Some(jobs) = jobs.get() {
                if jobs.is_empty() {
                    <p>{ tr!("No jobs ran on this runner in the {0} latest workflow runs of {1}.", runs.get(), target) }</p>
                } else {
                    { table_toolbar("jobs toolbar", html! {
                        <>
                            <TableSearch label={t("Search jobs")} value={filter.get()} onchange={move |text| filter.set(text)} />
                            { table_filter("jobs-result", t("Filter jobs by result"), result.get(), results(&jobs), move |value| result.set(value)) }
                        </>
                    }) }
                    <div class="cds--data-table-content">
                        <table aria-label={t("Recent jobs")} class="cds--data-table cds--data-table--sm">
                            <thead><tr>{ for [t("Job"), t("Result"), t("Started")].map(head) }</tr></thead>
                            <tbody aria-live="polite">
                                if !jobs.iter().any(wanted) { <tr><td colspan="3">{ t("No jobs match the search and filter.") }</td></tr> }
                                <>{ for jobs.iter().filter(|job| wanted(job)).map(row) }</>
                            </tbody>
                        </table>
                    </div>
                }
                <div class="toolbar">
                    if runs.get() < 100 { <Button size="sm" kind="tertiary" disabled={reading.get()} onclick={move |_| runs.set(if runs.get() < 50 { 50 } else { 100 })}>{ t("Look further back") }</Button> }
                    <span class="helper" role="status">{ if reading.get() { t("Reading…").into() } else if organization { tr!("From the 10 most recently changed repositories of {0}, up to {1} runs each.", target, (runs.get() / 2).max(1)) } else { tr!("From the {0} latest workflow runs.", runs.get()) } }</span>
                </div>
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
    host: RunnerDefaults,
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

#[derive(Properties, PartialEq)]
struct UsageProps {
    name: AttrValue,
    off: bool,
}

/// What the runner uses, measured on request because it asks for administrator authorization and counts files.
#[component]
fn RunnerUsageView(props: &UsageProps) -> Html {
    let op = use_operation();
    let usage = use_d::<Option<RunnerUsage>>();
    let name = props.name.clone();
    let measure = move |_| {
        let asked = runner_usage(&name);
        op.run(t("Measuring…"), async move {
            usage.set(Some(asked.await?));
            Ok(())
        });
    };
    html! {
        <section class="overview-part" aria-label={t("Usage")}>
            <h2 class="section-heading">{ t("Usage") }</h2>
            if let Some(now) = usage.get() {
                <dl class="details-list">
                    <dt>{ t("Processor") }</dt><dd>{ tr!("{0} % of one core", format!("{:.0}", now.cpu_percent)) }</dd>
                    <dt>{ t("Memory") }</dt><dd>{ tr!("{0} in {1} {2}", gib(now.memory_bytes), now.processes, if now.processes == 1 { t("process") } else { t("processes") }) }</dd>
                    <dt>{ t("Disk") }</dt><dd><ul class="name-list">{ for now.folders.iter().map(|folder| html! { <li key={folder.path.clone()}><LongText>{ tr!("{0} in {1}", gib(folder.bytes), folder.path) }</LongText></li> }) }</ul></dd>
                </dl>
            } else {
                <p class="helper">{ t("The runner and its job now, without Docker containers.") }</p>
            }
            <div><Button size="sm" kind="tertiary" disabled={props.off || op.is_busy()} onclick={measure}>{ if usage.get().is_some() { t("Measure again") } else { t("Measure usage") } }</Button></div>
            { op.status() }
        </section>
    }
}

#[derive(Properties, PartialEq)]
struct CleanScheduleProps {
    name: AttrValue,
    days: i64,
}

#[component]
fn CleanSchedule(props: &CleanScheduleProps) -> Html {
    let op = use_operation();
    let days = use_s(|| props.days.to_string());
    let saved = use_s(|| props.days);
    let wanted = days.get().trim().parse::<i64>().ok().filter(|days| (0..=365).contains(days));
    let name = props.name.clone();
    let save = move |_| {
        let Some(wanted) = wanted else { return };
        let asked = schedule_clean(&name, wanted);
        op.run(t("Saving…"), async move {
            asked.await?;
            saved.set(wanted);
            Ok(())
        });
    };
    html! {
        <section class="overview-part" aria-label={t("Scheduled cleaning")}>
            <h2 class="section-heading">{ t("Scheduled cleaning") }</h2>
            <NumberInput id="clean-days" label={t("Clean the work folder every (days)")} min={0} max={365} value={days.get()} onchange={move |value| days.set(value)}
                helper={t("0 means never. It also cleans when nobody is signed in, and waits while a job runs.")} invalid={if wanted.is_none() { t("Choose from 0 to 365 days.") } else { "" }} />
            <div><Button size="sm" kind="tertiary" disabled={op.is_busy() || wanted.is_none_or(|days| days == saved.get())} onclick={save}>{ t("Save schedule") }</Button></div>
            { op.status() }
        </section>
    }
}

#[derive(Properties, PartialEq)]
struct ServeProps {
    name: AttrValue,
    account: AttrValue,
    jit: bool,
    turn: usize,
}

/// Work the app does for this runner for as long as it runs: just-in-time jobs, or copies that follow the waiting jobs.
#[component]
fn ServeView(props: &ServeProps) -> Html {
    let op = use_operation();
    let now = use_d::<Option<Serving>>();
    let numbers = [use_s(|| "1".to_owned()), use_s(|| "4".to_owned()), use_s(|| "10".to_owned()), use_s(|| "0".to_owned())];
    use_live((props.name.clone(), props.turn), move |(name, _), live| {
        let name = name.clone();
        go(async move {
            if let Ok(mut all) = serving().await
                && live.on()
            {
                now.set(all.remove(name.as_str()));
            }
        });
    });
    let number = |at: usize, least: i64, most: i64| numbers[at].get().trim().parse::<i64>().ok().filter(|n| (least..=most).contains(n));
    let (min, max, idle, jobs) = (number(0, 1, 16), number(1, 1, 16), number(2, 1, 1440), number(3, 0, 10_000));
    let ready = if props.jit { jobs.is_some() } else { idle.is_some() && min.zip(max).is_some_and(|(min, max)| min <= max) };
    let (name, account, jit) = (props.name.clone(), props.account.clone(), props.jit);
    let start = move |_| {
        let scale = (!jit).then(|| AutoScale { min: min.unwrap_or(1), max: max.unwrap_or(1), idle_minutes: idle.unwrap_or(10) });
        let (asked, name) = (serve_runner(&name, &account, jobs.unwrap_or_default(), scale.as_ref()), name.clone());
        op.run(t("Starting…"), async move {
            now.set(asked.await?.remove(name.as_str()));
            Ok(())
        });
    };
    let name = props.name.clone();
    let stop = move |_| {
        let asked = stop_serving(&name);
        op.run(t("Stopping…"), async move {
            asked.await?;
            now.change(|now| {
                if let Some(now) = now {
                    now.state = t("Stopping").into();
                }
            });
            Ok(())
        });
    };
    let field = |at: usize, id: &'static str, label: &'static str, least: i64, most: i64| {
        let value = numbers[at];
        html! { <NumberInput {id} {label} min={least} max={most} value={value.get()} onchange={move |text| value.set(text)} /> }
    };
    let title = if jit { t("Serve just-in-time jobs") } else { t("Follow the waiting jobs") };
    let state = now.get();
    html! {
        <section class="overview-part" aria-label={title}>
            <h2 class="section-heading">{ title }</h2>
            <p class="helper">{ if jit {
                t("Registers this runner for one job at a time, for as long as this app runs. It asks for administrator authorization once.")
            } else {
                t("Adds copies while jobs wait for this runner’s labels and removes them when they are idle, for as long as this app runs. It asks for administrator authorization once.")
            } }{ " " }{ t("A GitHub App account works for one hour; then start it again.") }</p>
            if let Some(state) = state.as_ref().filter(|state| state.running) {
                <p role="status">{ match &state.scale {
                    Some(scale) => tr!("{0} to {1} runners. {2}", scale.min, scale.max, state.state),
                    None => state.state.clone(),
                } }</p>
                <div><Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={stop}>{ t("Stop") }</Button></div>
            } else {
                if jit {
                    { field(3, "serve-jobs", t("Jobs (0: until stopped)"), 0, 10_000) }
                } else {
                    { field(0, "scale-min", t("Runners that always stay"), 1, 16) }
                    { field(1, "scale-max", t("The most runners"), 1, 16) }
                    { field(2, "scale-idle", t("Remove idle copies after (minutes)"), 1, 1440) }
                }
                if let Some(state) = &state { <ErrorNotice error={state.error.clone()} /> }
                <div><Button size="sm" kind="tertiary" disabled={op.is_busy() || !ready || props.account.is_empty()} onclick={start}>{ t("Start") }</Button></div>
                if props.account.is_empty() { <p class="helper">{ t("Choose a GitHub account in the bar at the top first.") }</p> }
            }
            { op.status() }
        </section>
    }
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
    let status = html! { <div class="runner-status" role="group" aria-label={t("Status")}>{ runner_status(runner) }</div> };
    let remove = |size: &'static str| html! { <Button {size} kind="danger--tertiary" onclick={act("remove")}>{ tr!("Remove from {0}…", here()) }</Button> };
    if runner.damaged() {
        return html! {
            <>
                { status }
                <p>{ t("Only its name is known, so all the app can do is remove its service and files.") }</p>
                <div class="toolbar">{ remove("md") }{ props.refresh.clone() }</div>
            </>
        };
    }
    let (update, onaction) = (props.update.to_string(), props.onaction.clone());
    let text = |text: String| Html::from(text);
    let overview = || {
        let scope = match r.target.scope.as_str() {
            "org" => t("Organization"),
            "repo" => t("Repository"),
            _ => t("Enterprise"),
        };
        let mut items = vec![
            (t("Registered to"), text(format!("{scope} {}{}", r.target.name, if legacy { tr!(" on {0}", r.target.host) } else { String::new() }))),
            (t("Service"), html! { <>{ service_tag(runner) }{ if service.start_at_boot { t(" Starts at boot") } else { t(" Doesn’t start at boot") } }</> }),
            (t("On GitHub"), html! { <>{ github_state(runner, &account) }if let Some(github) = &runner.github { { tr!(" · runner ID {0}", github.id) } }</> }),
            (t("Labels"), html! { <LongText>{ labels_of(runner) + if runner.github.is_some() { "" } else { t(" (as saved here)") } }</LongText> }),
        ];
        if !legacy && r.target.scope == "org" {
            items.push((t("Runner group"), text(r.group.clone().filter(|group| !group.is_empty()).unwrap_or_else(|| t("Default").into()))));
        }
        let version = installed_version(runner);
        items.push((t("Runner version"), html! {
            <>
                { if version.is_empty() { t("Unknown").into() } else { version } }
                if !props.update.is_empty() { { " " }{ tag("blue", tr!("Update available: {0}", props.update)) } }
                if !record.previous_runner_version.is_empty() { { tr!(" · {0} kept for rollback", record.previous_runner_version) } }
                if r.disable_update == Some(true) { { t(" · automatic updates off") } }
            </>
        }));
        items.push((t("Kind"), if r.ephemeral == Some(true) { t("Ephemeral: takes one job, then unregisters") } else if r.is_jit() { t("Just-in-time: start serving jobs under Settings, or with ghrunner runner jit") } else { t("Persistent") }.into()));
        let folder = r.workspace.clone().filter(|folder| !folder.is_empty()).unwrap_or_else(|| t("Default").into()) + if record.workspace_created { t(" · created by setup") } else { "" };
        let folders: Vec<String> = r.folders.iter().flatten().map(|folder| format!("{} ({})", folder.path, if folder.access == "write" { t("read and write") } else { t("read only") })).collect();
        let list = |items: Vec<String>| html! { <ul class="name-list">{ for items.into_iter().map(|item| html! { <li key={item.clone()}>{ item }</li> }) }</ul> };
        let files = vec![
            (t("Runs as"), html! {
                <><strong>{ r.user.clone() }</strong>{ if record.user_created { t(" · created by setup ") } else { t(" · existed before setup ") } }
                    <button type="button" class="link-button" disabled={legacy || !record.installed} onclick={act("user")}>{ t("Change user…") }</button></>
            }),
            (t("Other runners of this user"), if props.others.is_empty() { t("None").into() } else { list(grouped(&props.others)) }),
            (t("Work folder"), text(folder)),
            (t("Extra folders"), if folders.is_empty() { t("None").into() } else { list(folders) }),
        ];
        let mut access = vec![
            (t("Profile"), if r.profile.as_deref() == Some("standard") { t("Standard") } else { t("Restricted: no login, SSH, SFTP or sudo") }.into()),
            (t("Docker"), match (r.docker == Some(true), r.docker_rootful == Some(true)) {
                (false, _) => t("No access"),
                (true, true) => t("Rootful: administrator-equivalent"),
                (true, false) => t("Rootless: its own daemon as the runner user"),
            }.into()),
            (t("Outbound network"), html! { <LongText>{ outbound_text(r.outbound.as_deref().unwrap_or_default()) }</LongText> }),
        ];
        if let Some(env) = &r.env {
            access.push((t("Variables for jobs"), html! { <LongText>{ env.keys().cloned().collect::<Vec<_>>().join(", ") }</LongText> }));
        }
        let limit = |value: Option<i64>, unit: f64, what: &str| value.filter(|value| *value != 0).map(|value| format!("{} {what}", value as f64 / unit));
        let limits: Vec<String> = [limit(r.cpu_percent, 100.0, "processors"), limit(r.memory_mb, 1024.0, t("GiB of memory"))].into_iter().flatten().collect();
        if !limits.is_empty() {
            access.push((t("Limits"), text(limits.join(" and "))));
        }
        html! {
            <div class="overview">
                { part(t("Registration and service"), facts(items)) }
                { part(t("User and files"), facts(files)) }
                { part(t("Access and limits"), facts(access)) }
                <RunnerUsageView name={r.name.clone()} off={!record.installed} />
                { part(t("Security controls"), html! { <>
                    <>{ for record.controls.iter().map(|item| html! {
                        <div key={item.name.clone()} class="details-row"><dt>{ item.name.clone() }</dt>
                            <dd><strong class={(item.available && !item.enforced).then_some("risk")}>{ if !item.available { t("Not available") } else if item.enforced { t("In force") } else { t("Not in force") } }</strong>{ format!(" · {}", item.detail) }</dd></div>
                    }) }</>
                    if record.controls.is_empty() { <dt>{ t("State") }</dt><dd>{ t("Not checked yet. Repair the runner to check them.") }</dd> }
                </> }) }
            </div>
        }
    };
    let jobs = || {
        if legacy {
            html! { <p>{ tr!("GitHub can’t list jobs for {0}.", r.target.name) }</p> }
        } else if account.is_empty() {
            html! { <p>{ t("Choose a GitHub account in the bar at the top to read recent jobs.") }</p> }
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
                <div><Button size="sm" kind="tertiary" onclick={move |_| logs.change(|logs| *logs += 1)}>{ if read > 0 { t("Read again") } else { t("Read logs") } }</Button></div>
                // On this computer each read asks for authorization, so only the button reads again.
                if read > 0 {
                    <LogsView key={read} name={r.name.clone()} turn={if is_here() { 0 } else { props.turn }} />
                } else {
                    <p class="description">{ if is_here() { t("Reading logs asks for administrator authorization.") } else { t("Logs are read as an administrator.") } }</p>
                }
            </div>
        },
        html! {
            <>
                <RunnerSettings runner={runner.clone()} all={props.all.clone()} host={props.host.clone()} profile={account.clone()} onrenamed={props.onrenamed.clone()} />
                <section class="ops-panel" aria-label={t("Maintenance")}>
                    <h2 class="section-heading">{ t("Maintenance") }</h2>
                    <div class="toolbar">
                        <Button size="sm" kind="tertiary" disabled={legacy && !record.registered} onclick={act(if record.registered { "repair" } else { "resume" })}>{ if record.registered { t("Repair…") } else { t("Finish setup…") } }</Button>
                        <Button size="sm" kind="tertiary" disabled={!service.installed && !boot} onclick={act(if boot { "disable" } else { "enable" })}>{ if boot { t("Don’t start at boot…") } else { t("Start at boot…") } }</Button>
                        <Button size="sm" kind="tertiary" disabled={legacy} onclick={act("rename")}>{ t("Rename…") }</Button>
                        <Button size="sm" kind="tertiary" disabled={legacy || !record.installed} onclick={act("user")}>{ t("Change user…") }</Button>
                        <Button size="sm" kind="tertiary" disabled={legacy || !record.registered || r.is_jit()} onclick={act("register")}>{ t("Register again…") }</Button>
                        <Button size="sm" kind="tertiary" disabled={!record.workspace_created || !record.installed} onclick={act("clean")}>{ t("Clean work folder…") }</Button>
                        <Button size="sm" kind="tertiary" disabled={!record.installed} onclick={act("update")}>{ t("Change runner version…") }</Button>
                        if !record.previous_runner_version.is_empty() { <Button size="sm" kind="tertiary" onclick={act("rollback")}>{ tr!("Roll back to {0}…", record.previous_runner_version) }</Button> }
                    </div>
                    <p class="helper">{ tr!("Last changed {0}. {1} {2}", date_time(&record.updated), if record.registered { t("Registered on GitHub.") } else { t("Not registered.") }, if record.installed { t("Service installed.") } else { t("Service not installed.") }) }</p>
                    if !record.steps.is_empty() { { step_list(&record.steps, t("Last setup or repair")) } }
                    if record.workspace_created && record.installed { <CleanSchedule key={format!("clean-{}", r.name)} name={r.name.clone()} days={record.clean_days} /> }
                    if !legacy && record.installed && is_here() { <ServeView key={format!("serve-{}", r.name)} name={r.name.clone()} account={account.clone()} jit={r.is_jit()} turn={props.turn} /> }
                    <h2 class="section-heading">{ t("Remove") }</h2>
                    <p>{ tr!("Stops the runner and deletes it from {0}. You choose what happens to its user, work folder and GitHub registration.", here()) }</p>
                    { remove("sm") }
                </section>
            </>
        },
    ];
    html! {
        <>
            if legacy { { notice("warning", t("Registered on a target this version doesn’t manage"), t("It keeps running and can be stopped, repaired or removed here. Unregister it on that host’s runner settings page.")) } }
            { status }
            <div class="toolbar">
                if !record.registered && !runner.problem.is_empty() && !legacy { <Button size="md" onclick={act("resume")}>{ t("Finish setup…") }</Button> }
                if runner.dropped_by_github() && !legacy { <Button size="md" onclick={act("register")}>{ t("Register again…") }</Button> }
                if !update.is_empty() { <Button size="md" onclick={move |_| onaction.emit(("update", update.clone()))}>{ t("Update runner…") }</Button> }
                if service.running { <Button size="md" kind="tertiary" onclick={act("stop")}>{ t("Stop…") }</Button> } else { <Button size="md" kind="tertiary" disabled={!service.installed} onclick={act("start")}>{ t("Start…") }</Button> }
                <Button size="md" kind="ghost" disabled={!service.installed} onclick={act("restart")}>{ t("Restart…") }</Button>
                <Button size="md" kind="ghost" disabled={account.is_empty() || runner.github.is_none() || legacy} onclick={act("labels")}>{ t("Edit labels") }</Button>
                { props.refresh.clone() }
            </div>
            <Tabs label={t("Runner details")} titles={[t("Overview"), t("Jobs"), t("Logs"), t("Settings")].map(AttrValue::from).to_vec()} selected={tab.get()} onchange={move |index| tab.set(index)} {panels} />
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
    let editing = use_d::<Option<String>>(); // the user whose access is being edited
    let defaults = use_d::<Option<RunnerDefaults>>();
    let request = use_d::<usize>();
    let filter = use_kept::<String>(format!("runners {}", current_address()));
    let state = use_kept::<String>(format!("runners by status {}", current_address()));
    let sort = use_kept::<Option<(usize, bool)>>(format!("runners order {}", current_address())); // the column, and whether downwards
    let paging = use_s(|| (1usize, 25usize));
    let updated = use_d::<String>();
    let selected = use_d::<Vec<String>>();
    let bulk = use_d::<Option<(&'static str, Vec<LocalRunner>)>>();
    let due = use_d::<bool>(); // a refresh that came up while the window was hidden
    let profile = props.profile.clone();
    let asking = use_d::<bool>();
    let again = use_d::<bool>();
    // One read at a time: a newer one would drop the answer of a slow computer again and again, so the list would stay old.
    let reload = move || if asking.get() { again.quiet(true) } else { request.change(|request| *request += 1) };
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
        asking.quiet(true);
        again.quiet(false);
        let (asked, profile) = (local_runners(profile), profile.clone());
        go(async move {
            let answer = asked.await;
            if !live.on() {
                return;
            }
            asking.quiet(false);
            match answer {
                Ok(read) => {
                    error.quiet(String::new());
                    updated.quiet(js_sys::Date::new_0().to_locale_time_string("default").into());
                    items.set(Some(read));
                }
                Err(failure) => error.set(failure),
            }
            if again.get() {
                return reload(); // something changed while it read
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
            request.change(|request| *request += 1); // an answer still on its way has the old name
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
            <Button size="md" kind="ghost" icon={&RENEW} onclick={move |_| reload()}>{ t("Refresh") }</Button>
            if !updated.get().is_empty() { <span class="cell-detail">{ tr!("Updated {0}", updated.get()) }</span> }
        </>
    };
    let messages = html! {
        <>
            <ErrorNotice error={error.get()} title={tr!("Couldn’t read the runners on {0}", here())} />
            if !error.get().is_empty() { <div><Button size="md" kind="tertiary" onclick={move |_| reload()}>{ t("Try again") }</Button></div> }
            if !said.get().is_empty() { <p role="status" class="feedback">{ said.get() }</p> }
            if !known && error.get().is_empty() { { loading(tr!("Reading runners on {0}…", here())) } }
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
            item(t("Open"), opening()),
            item(t("Logs…"), on("logs")).off(!record.installed),
            item(t("Recent jobs…"), on("jobs")).off(!can_remote || r.target.scope != "repo"),
            Entry::Divider,
            if service.running { item(t("Stop…"), on("stop")) } else { item(t("Start…"), on("start")).off(!service.installed) },
            item(t("Restart…"), on("restart")).off(!service.installed),
            item(if boot { t("Don’t start at boot…") } else { t("Start at boot…") }, on(if boot { "disable" } else { "enable" })).off(!service.installed && !boot),
            Entry::Divider,
            item(t("Edit labels"), on("labels")).off(!can_remote),
            item(t("Rename…"), on("rename")).off(legacy || damaged),
            item(t("Change user…"), on("user")).off(legacy || damaged || !record.installed),
            item(if record.registered { t("Repair…") } else { t("Finish setup…") }, on(if record.registered { "repair" } else { "resume" })).off(!record.registered && (legacy || damaged)),
            item(t("Clean work folder…"), on("clean")).off(!record.workspace_created || !record.installed),
            item(t("Change runner version…"), on("update")).off(!record.installed),
        ];
        if !record.previous_runner_version.is_empty() {
            menu.push(item(tr!("Roll back to {0}…", record.previous_runner_version), on("rollback")));
        }
        menu.extend([Entry::Divider, item(t("Remove…"), on("remove")).danger()]);
        let (of, to, picked, open_page) = (runner.clone(), update.clone(), r.name.clone(), opening());
        let up_to_date = update.is_empty();
        let sharing = all.iter().filter(|other| other.record.request.user == r.user && other.name() != r.name).count();
        html! {
            <tr key={r.name.clone()}>
                <td class="cds--table-column-checkbox" aria-live="off">
                    <RowBox id={format!("select-{}", r.name)} name={format!("select-{}", r.name)} label={tr!("Select {0}", r.name)} checked={selected.get().contains(&r.name)} onchange={move |on| selected.set(toggled(&selected.get(), &picked, on))} />
                </td>
                <td>
                    <button type="button" id={format!("runner-{}", r.name)} class="link-button runner-name" onclick={move |_| open_page()}>{ r.name.clone() }</button>
                    <span class="cell-detail cell-detail--clamped" title={r.target.name.clone()}>{ if legacy { format!("{}/{}", r.target.host, r.target.name) } else { r.target.name.clone() } }</span>
                    <span class="cell-detail user-note">{ tr!("Runs as {0}", r.user) }</span>
                    if legacy { <button type="button" class="link-button cell-detail" onclick={|_| open(MIGRATION_GUIDE)}>{ t("How to migrate this runner") }</button> }
                </td>
                <td class="status-cell">{ runner_status(runner) }</td>
                <td class="short-cell">{ if version.is_empty() { t("Unknown").into() } else { version } }if !up_to_date { <span class="cell-detail cell-detail--warning">{ tr!("Update available: {0}", update) }</span> }</td>
                <td class="labels-cell"><LongText class="cell-detail">{ labels_of(runner) }</LongText></td>
                <td class="setup-cell">{ r.user.clone() }
                    if sharing > 0 { <span class="cell-detail">{ tr!("Shared with {0}", count_of(sharing, "other runner")) }</span> }
                    <span class="cell-detail">{ format!("{} · {}",
                    if r.docker != Some(true) { t("No Docker") } else if r.docker_rootful == Some(true) { t("Rootful Docker") } else { t("Rootless Docker") }, if boot { t("starts at boot") } else { t("doesn’t start at boot") }) }</span></td>
                <td class="actions-cell"><div class="toolbar" role="group" aria-label={tr!("Actions for {0}", r.name)}>
                    if !record.registered && !runner.problem.is_empty() && !legacy && !damaged { <Button size="sm" kind="tertiary" onclick={press("resume")}>{ t("Finish setup…") }</Button> }
                    if runner.dropped_by_github() && !legacy { <Button size="sm" kind="tertiary" onclick={press("register")}>{ t("Register again…") }</Button> }
                    if !up_to_date { <Button size="sm" kind="tertiary" onclick={move |_| act(&of, "update", to.clone())}>{ t("Update…") }</Button> }
                    if record.registered && !service.installed { <Button size="sm" kind="tertiary" onclick={press("repair")}>{ t("Repair…") }</Button> }
                    if up_to_date && record.registered && !r.is_jit() && service.installed && !service.running { <Button size="sm" kind="tertiary" onclick={press("start")}>{ t("Start…") }</Button> }
                    if up_to_date && service.running { <Button size="sm" kind="ghost" onclick={press("stop")}>{ t("Stop…") }</Button> }
                    <MenuButton label={t("Actions")} about={format!("runner-{}", r.name)} items={menu} />
                </div></td>
            </tr>
        }
    };
    let table = || {
        let old: Vec<String> = outdated(&all, &offered).iter().map(|runner| runner.name().to_owned()).collect();
        let mut shown: Vec<&LocalRunner> = all.iter().filter(|runner| {
            let text = format!("{} {} {} {} {}", runner.name(), runner.target().name, runner.record.request.user, labels_of(runner), status_of(runner).text);
            matches(&text, &filter.get()) && in_state(runner, &state.get(), old.iter().any(|name| name == runner.name()))
        }).collect();
        if let Some((column, down)) = sort.get() {
            let cell = |runner: &LocalRunner| match column {
                0 => runner.name().to_owned(),
                1 => status_of(runner).text.to_owned(),
                2 => installed_version(runner),
                3 => labels_of(runner),
                _ => runner.record.request.user.clone(),
            };
            shown.sort_by(|a, b| {
                let order = natural(&cell(a), &cell(b));
                if down { order.reverse() } else { order }
            });
        }
        let (page, size) = paging.get();
        let page = page.min(shown.len().div_ceil(size).max(1));
        let visible: Vec<&LocalRunner> = shown.iter().skip((page - 1) * size).take(size).copied().collect();
        let names: Vec<String> = shown.iter().map(|runner| runner.name().to_owned()).collect();
        let picked = names.iter().filter(|name| selected.get().contains(name)).count();
        let chosen: Vec<LocalRunner> = all.iter().filter(|runner| selected.get().iter().any(|name| name == runner.name())).cloned().collect();
        let none = chosen.is_empty();
        let hidden = chosen.iter().filter(|runner| !shown.iter().any(|item| item.name() == runner.name())).count();
        let on = |kind: &'static str| {
            let chosen = chosen.clone();
            move || change(kind, chosen.clone())
        };
        let mut more: Vec<Entry> = VERBS.iter().filter(|verb| !QUICK.contains(&verb.name)).map(|verb| item(format!("{}…", t(verb.several)), on(verb.name))).collect();
        more.extend([item(t("Edit labels…"), on("labels")).off(profile.is_empty()), Entry::Divider, item(t("Remove…"), on("remove")).danger()]);
        let every = !names.is_empty() && picked == names.len();
        let toggle_all = {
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
                { table_toolbar("runners table toolbar", html! {
                    <>
                        <TableSearch label={t("Search runners")} value={filter.get()} onchange={move |text| { paging.quiet((1, paging.get().1)); filter.set(text); }} />
                        { table_filter("runners-state", t("Filter runners by status"), state.get(), STATES.map(|(value, text)| choice(value, t(text))).into(), move |value| { paging.quiet((1, paging.get().1)); state.set(value); }) }
                    </>
                }) }
                <div class="toolbar bulk-bar" role="group" aria-label={t("Change selected runners")}>
                    <span class="helper">{ if none { t("Select runners to change them together:").into() } else if hidden > 0 { tr!("{0} selected, {1} not shown:", chosen.len(), hidden) } else { tr!("{0} selected:", chosen.len()) } }</span>
                    { for QUICK.iter().map(|kind| { let on = on(kind); html! { <Button key={*kind} size="sm" kind="ghost" disabled={none} onclick={move |_| on()}>{ format!("{}…", bulk_title(kind)) }</Button> } }) }
                    <MenuButton label={t("More")} disabled={none} items={more} />
                </div>
            </>
        };
        let heads = html! {
            <>
                <th aria-live="off" scope="col" class="cds--table-column-checkbox">
                    <RowBox id="select-all" name="select-all" label={t("Select all runners in the list")} disabled={names.is_empty()} checked={every} some={picked > 0 && !every} onchange={toggle_all} />
                </th>
                { for [(t("Runner"), ""), (t("Status"), ""), (t("Version"), ""), (t("Labels"), "labels-cell"), (t("Runs as"), "setup-cell")].into_iter().enumerate().map(|(index, (text, class))| {
                    let (down, next) = sorting(sort.get(), index);
                    html! { <SortHead key={index} {text} {class} {down} onclick={move |_| sort.set(next)} /> }
                }) }
                { head(t("Actions")) }
            </>
        };
        html! {
            <TableContainer title={tr!("Runners on {0}", here())} description={summary(&all) + &shown_of(shown.len(), all.len())} class="cds--data-table--sort" {toolbar} head={heads}
                footer={if shown.len() > 25 { html! { <Pagination {page} {size} sizes={vec![25, 50, 100]} total={shown.len()} onchange={move |next| paging.set(next)} /> } } else { Html::default() }}>
                if shown.is_empty() { <tr><td colspan="7">{ t("No runners match the search and filter.") }</td></tr> }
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
                    if !empty { <Button size="md" icon={&ADD} disabled={unsupported} onclick={move |_| adding.set(Some(false))}>{ t("Add runner") }</Button> }
                    if count > 0 { <Button size="md" kind="tertiary" onclick={move |_| change("update", old.clone())}>{ tr!("Update all ({0})…", count) }</Button> }
                    { refresh.clone() }
                </div>
                if unsupported { { notice("info", tr!("Setup isn’t available on {0}", here()), host.reason.clone()) } }
                { messages.clone() }
                if empty {
                    <EmptyState title={tr!("No runners on {0} yet", here())}>
                        <p>{ tr!("A runner registers with a repository or organization on github.com and runs its jobs on {0}, as a service under its own restricted user.", here()) }</p>
                        <ul class="plain-list">
                            <li><strong>{ t("Add runner with a token") }</strong>{ t(": copy a one-hour registration token from the runner settings page on GitHub. No account is saved.") }</li>
                            <li><strong>{ t("Connect GitHub account") }</strong>{ t(": pick targets from a list, and manage labels, groups and removal from here.") }</li>
                        </ul>
                        <div class="toolbar">
                            <Button size="md" icon={&ADD} disabled={unsupported} onclick={move |_| adding.set(Some(true))}>{ t("Add runner with a token") }</Button>
                            if props.profiles.is_empty() { <Button size="md" kind="tertiary" onclick={move |_| onconnect.emit(())}>{ t("Connect GitHub account") }</Button> }
                        </div>
                    </EmptyState>
                }
                if known && !empty { { table() }<UsersTable all={all.clone()} onedit={move |user| editing.set(Some(user))} onmove={{
                    let all = all.clone();
                    move |name: String| if let Some(runner) = all.iter().find(|runner| *runner.name() == *name) { act(runner, "user", String::new()) }
                }} /> }
            </>
        }
    };
    let page = || {
        let Some(runner) = all.iter().find(|item| item.name() == name) else {
            let onopen = props.onopen.clone();
            return html! {
                if known {
                    <EmptyState title={tr!("This runner isn’t on {0}", here())}>
                        <p>{ t("It may have been removed.") }</p>
                        <div class="toolbar"><Button size="md" kind="tertiary" onclick={move |_| onopen.emit(String::new())}>{ t("Show all runners") }</Button></div>
                    </EmptyState>
                }
            };
        };
        let user = &runner.record.request.user;
        let others: Vec<String> = all.iter().filter(|item| item.record.request.user == *user && item.name() != name).map(|item| item.name().to_owned()).collect();
        let (of, from, renamed) = (runner.clone(), name.clone(), renamed.clone());
        html! {
            <RunnerPage key={name.clone()} runner={runner.clone()} all={all.clone()} host={host.clone()} refresh={refresh.clone()} turn={request.get()} {others} account={profile.clone()} update={update_for(runner, &offered)}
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
        let labels = |runner: &LocalRunner| kind == "labels" && chosen.iter().any(|one| copies_of(one, &all).iter().any(|copy| copy.name() == runner.name())); // copies follow
        let current: Vec<LocalRunner> = all.iter().filter(|runner| chosen.iter().any(|other| other.name() == runner.name()) || labels(runner)).cloned().collect();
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
                <Dialog passive=true scrolling=true heading={tr!("{0} of {1}{2}", if kind == "logs" { t("Logs") } else { t("Recent jobs") }, of, on_computer())} onclose={move |()| action.set(None)}>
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
                        let text = if problem.is_empty() { tr!("Renamed {0} to {1}.", of, to) } else { problem };
                        renamed(&of, to, text);
                    }
                };
                html! { <RenameRunner {runner} account={able} {onclose} /> }
            }
            "register" => html! { <RegisterRunner {runner} account={able} onclose={move |(done, changed): (bool, bool)| closed(if done { t("Registered again") } else { "" })((done || changed, String::new()))} /> },
            "labels" => html! { <EditLabels copies={copies_of(&runner, &all).into_iter().cloned().collect::<Vec<_>>()} {runner} account={profile.clone()} onclose={move |()| action.set(None)} /> },
            "resume" => html! { <AddRunner profiles={props.profiles.clone()} active={profile.clone()} initial={Some(runner.record.request)} all={all.iter().filter(|other| other.name() != of).cloned().collect::<Vec<_>>()} onclose={plain("")} /> },
            "user" => html! { <ChangeUser {runner} all={all.clone()} os={host.os.clone()} onclose={plain(t("User changed"))} /> },
            "update" => html! { <RunnerVersion key="update" {runner} {target} onclose={plain(t("Updated"))} /> },
            "rollback" => html! { <RunnerVersion key="rollback" {runner} rollback=true onclose={plain(t("Rolled back"))} /> },
            _ => html! { <ControlRunner {runner} verb={kind} onclose={closed(verb(kind).map_or("", |verb| t(verb.done)))} /> },
        }
    };
    html! {
        <section class="stack" aria-label={if name.is_empty() { tr!("Runners on {0}", here()) } else { tr!("Runner {0}", name) }}>
            if name.is_empty() { { list() } } else { { messages.clone() }{ page() } }
            if let Some(token) = adding.get().filter(|_| !unsupported) { <AddRunner profiles={props.profiles.clone()} active={profile.clone()} {token} all={all.clone()} onclose={move |_| adding.set(None)} /> }
            { bulk.get().map(bulk_dialog).unwrap_or_default() }
            { action.get().map(dialog).unwrap_or_default() }
            if let Some(user) = editing.get() {
                <EditUser user={user.clone()} all={all.clone()} host={host.clone()} onclose={move |changed: bool| {
                    editing.set(None);
                    if changed { said.set(format!("{}: {user}", t("Access changed"))); }
                }} />
            }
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
