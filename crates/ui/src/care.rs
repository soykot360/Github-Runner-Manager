//! What a change does about a running job, the variables and limits of jobs, and registering a runner again.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::Value;
use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::overlay::*;
use crate::shared::*;
use crate::state::*;

#[derive(Properties, PartialEq)]
pub struct JobChoiceProps {
    pub id: AttrValue,
    /// leave, wait, cancel or nothing chosen yet.
    pub value: AttrValue,
    pub onchange: Callback<String>,
    pub cancel: AttrValue,
    #[prop_or_default]
    pub leave: AttrValue,
    #[prop_or(true)]
    pub can_wait: bool,
    #[prop_or_default]
    pub disabled: bool,
}

/// What a change does about a running job: leave the runner as it is, wait for the job, or cancel it.
#[component]
pub fn JobChoice(props: &JobChoiceProps) -> Html {
    let button = |value: &'static str, text: AttrValue| (format!("{}-{value}", props.id).into(), choice(value, text));
    let mut items = vec![button("wait", t("Wait until the job finishes, then go ahead").into()), button("cancel", props.cancel.clone())];
    items[0].1.disabled = !props.can_wait;
    if !props.leave.is_empty() {
        items.insert(0, button("leave", props.leave.clone()));
    }
    html! { <RadioGroup legend={t("If a job is running")} name={props.id.clone()} value={props.value.clone()} disabled={props.disabled} onchange={props.onchange.clone()} {items} /> }
}

/// Follows a call that first waits for a job. Only while it waits can the person stop it: the change itself runs to its
/// end. Give id to the call; leaving the page stops waiting too.
#[derive(Clone)]
pub struct Waiting {
    pub id: Rc<String>,
    shown: S<bool>,
    call: Rc<WaitingCall>,
}

#[derive(Default)]
struct WaitingCall {
    now: Cell<bool>,
    stopped: Cell<bool>,
    stop: RefCell<Stop>,
}

impl WaitingCall {
    fn stop(&self) {
        if self.now.get() {
            self.stopped.set(true);
            let stop = self.stop.borrow().clone();
            stop.stop();
        }
    }
}

#[hook]
pub fn use_waiting() -> Waiting {
    let id = use_id("wait");
    let shown = use_d::<bool>();
    let call = use_memo((), |()| WaitingCall::default());
    let (runner, state) = (id.clone(), call.clone());
    use_effect_with((), move |()| {
        let seen = state.clone();
        let listener = on_event("runner:progress", move |progress: Progress| {
            if progress.runner == *runner && progress.step.name == "wait" {
                seen.now.set(progress.step.status == "running");
                shown.set(seen.now.get());
            }
        });
        move || {
            drop(listener);
            state.stop();
        }
    });
    Waiting { id, shown, call }
}

impl Waiting {
    pub fn on(&self) -> bool {
        self.shown.get()
    }

    pub fn stop(&self) {
        self.call.stop();
    }

    pub async fn follow<T: 'static>(&self, call: Call<T>) -> Answer<T> {
        self.call.stop.replace(call.stop.clone());
        self.call.stopped.set(false);
        let answer = call.await;
        self.call.now.set(false);
        self.shown.set(false);
        if answer.is_err() && self.call.stopped.get() { Err(t("Stopped waiting for the job.").into()) } else { answer }
    }
}

/// Variables and limits as they are typed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JobSettings {
    pub env: Vec<(String, String)>,
    pub cpus: String,
    pub memory: String,
}

/// The same limit as check_env in core.
const MAX_ENV: usize = 50;

fn number(text: &str) -> Option<f64> {
    text.trim().parse().ok().filter(|number: &f64| number.is_finite())
}

fn limit_problem(text: &str, least: f64) -> String {
    if text.trim().is_empty() || number(text).is_some_and(|number| number >= least) { String::new() } else { tr!("Enter a number from {0}, or leave it empty.", least) }
}

impl JobSettings {
    pub fn of(request: &RunnerRequest) -> Self {
        let text = |value: Option<i64>, unit: f64| value.filter(|value| *value != 0).map(|value| (value as f64 / unit).to_string()).unwrap_or_default();
        JobSettings {
            env: request.env.iter().flatten().map(|(name, value)| (name.clone(), value.as_str().unwrap_or_default().into())).collect(),
            cpus: text(request.cpu_percent, 100.0),
            memory: text(request.memory_mb, 1024.0),
        }
    }

    pub fn put_in(&self, request: &mut RunnerRequest) {
        let limit = |text: &str, unit: f64| number(text).map(|number| (number * unit).round() as i64).filter(|value| *value != 0);
        request.env = (!self.env.is_empty()).then(|| self.env.iter().map(|(name, value)| (name.trim().to_owned(), Value::from(value.as_str()))).collect());
        request.cpu_percent = limit(&self.cpus, 100.0);
        request.memory_mb = limit(&self.memory, 1024.0);
    }

    /// The same rules as check_env in core.
    fn env_problem(&self, index: usize) -> &'static str {
        let name = self.env[index].0.trim();
        let upper = name.to_ascii_uppercase();
        if upper == "PATH" || ["GITHUB_", "RUNNER_", "ACTIONS_RUNNER_INPUT_"].iter().any(|start| upper.starts_with(start)) {
            return t("The runner sets this one itself.");
        }
        if name.starts_with(|first: char| first.is_ascii_digit()) || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
            return t("Use letters, digits and underscores, not starting with a digit.");
        }
        let first = self.env.iter().position(|(other, _)| other.trim() == name);
        if !name.is_empty() && first != Some(index) { t("This name is already in the list.") } else { "" }
    }

    pub fn valid(&self) -> bool {
        (0..self.env.len()).all(|index| !self.env[index].0.trim().is_empty() && self.env_problem(index).is_empty())
            && limit_problem(&self.cpus, 0.1).is_empty()
            && limit_problem(&self.memory, 0.5).is_empty()
    }
}

/// What a runner may reach, as the core writes it: nothing for no limit, web, or sites: and names with commas between.
pub fn outbound_text(outbound: &str) -> String {
    match outbound.strip_prefix("sites:") {
        Some("") => t("This computer and GitHub only").into(),
        Some(sites) => tr!("This computer, GitHub and {0}", sites.replace(',', ", ")),
        None if outbound == "web" => t("Ports 53, 80 and 443 only; destinations aren’t filtered").into(),
        None => t("Not limited").into(),
    }
}

/// none, rootless or rootful.
pub fn docker_of(request: &RunnerRequest) -> &'static str {
    match (request.docker == Some(true), request.docker_rootful == Some(true)) {
        (false, _) => "none",
        (true, false) => "rootless",
        (true, true) => "rootful",
    }
}

#[derive(Properties, PartialEq)]
pub struct ProfileFieldProps {
    pub id: AttrValue,
    pub standard: bool,
    pub os: AttrValue,
    pub onchange: Callback<bool>,
}

#[component]
pub fn ProfileField(props: &ProfileFieldProps) -> Html {
    let (id, onchange) = (&props.id, props.onchange.clone());
    html! {
        <>
            <RadioGroup legend={t("Profile")} name={id.clone()} value={if props.standard { "standard" } else { "restricted" }}
                items={vec![(format!("{id}-restricted").into(), choice("restricted", t("Restricted service user (recommended): no login, SSH, SFTP or sudo; sandboxed service; rootless Docker only"))),
                    (format!("{id}-standard").into(), choice("standard", t("Standard: no SSH denial or service sandbox; allows rootful Docker")))]}
                onchange={move |value: String| onchange.emit(value == "standard")} />
            <p class="helper">{ if props.standard { t("Inbound logins as the runner user follow the computer’s normal rules.") } else {
                t("Inbound: the runner user can’t sign in, and SSH and SFTP logins as it are refused. This is separate from the optional outbound port limit under Folders, Docker, network and limits.") } }
                if props.os == "darwin" { { t(" On macOS the service runs as the user without a separate sandbox.") } }</p>
        </>
    }
}

#[derive(Properties, PartialEq)]
pub struct DockerFieldProps {
    pub id: AttrValue,
    /// none, rootless or rootful.
    pub value: AttrValue,
    pub standard: bool,
    pub host: RunnerDefaults,
    pub onchange: Callback<String>,
}

#[component]
pub fn DockerField(props: &DockerFieldProps) -> Html {
    let host = &props.host;
    let mut items = vec![choice("none", t("No Docker")), choice("rootless", t("Rootless Docker")), choice("rootful", if host.os == "windows" { t("Docker of this computer (docker-users group)") } else { t("Rootful Docker (docker group)") })];
    items[1].disabled = host.os != "linux";
    items[2].disabled = props.value != "rootful" && (!props.standard || !host.docker.supported);
    let about = match props.value.as_str() {
        "rootless" => t("Docker’s own daemon running as the runner user. Containers can’t gain root on the computer; they run outside the service sandbox."),
        "rootful" => &host.docker.grant,
        _ if host.docker.rootless => t("Off by default."),
        _ => &host.docker.rootless_reason,
    };
    html! {
        <>
            <Select id={props.id.clone()} label={t("Docker for jobs")} value={props.value.clone()} {items} helper={about.to_owned()} onchange={props.onchange.clone()} />
            if !props.standard { <p class="helper">{ t("Rootful Docker needs the Standard profile.") }</p> }
            if props.value == "rootful" { { notice("warning", t("Administrator-equivalent access"), t("Jobs that can use the root Docker socket can control the computer. This is outside the restricted profile; only use it for trusted workflows.")) } }
        </>
    }
}

#[derive(Properties, PartialEq)]
pub struct OutboundFieldProps {
    pub id: AttrValue,
    pub value: AttrValue,
    pub os: AttrValue,
    /// Whether it has Docker or the Standard profile, which the website limit can't hold.
    pub open: bool,
    pub onchange: Callback<String>,
}

#[component]
pub fn OutboundField(props: &OutboundFieldProps) -> Html {
    // What is typed, with its line breaks, which the value does not keep.
    let typed = use_s(|| props.value.strip_prefix("sites:").unwrap_or_default().replace(',', "\n"));
    let sites = props.value.starts_with("sites:");
    let mut choices = vec![choice("", t("No limit")), choice("web", t("Web ports only, to any host")), choice("sites", t("Only the websites I list"))];
    choices[1].disabled = props.os == "darwin";
    choices[2].disabled = props.os != "linux" || (props.open && !sites);
    let helper = match (&*props.os, &*props.value) {
        ("darwin", _) => t("Not available on macOS: it has no per-user firewall rule."),
        (_, "web") => t("Only DNS, HTTP and HTTPS ports: SSH and every other port are blocked. Destinations aren’t filtered, so any host on ports 53, 80 and 443 stays reachable."),
        _ if sites => t("Everything else is blocked, also name lookups and programs that ignore proxy settings."),
        ("linux", _) if props.open => t("A list of websites needs the Restricted profile without Docker."),
        ("linux", _) => t("The runner user can connect to anything."),
        _ => t("A list of websites needs Linux."),
    };
    let list_id = format!("{}-sites", props.id);
    let about = format!("{list_id}-about");
    let select = {
        let onchange = props.onchange.clone();
        move |value: String| onchange.emit(if value == "sites" { site_list(&typed.get()) } else { value })
    };
    let edit = {
        let onchange = props.onchange.clone();
        move |event: InputEvent| {
            let text = event.target_unchecked_into::<web_sys::HtmlTextAreaElement>().value();
            onchange.emit(site_list(&text));
            typed.set(text);
        }
    };
    html! {
        <div class="stack-tight">
            <Select id={props.id.clone()} label={t("Outbound network")} value={if sites { "sites".into() } else { props.value.clone() }} items={choices} helper={helper} onchange={select} />
            if sites {
                <div class="cds--form-item">
                    <label for={list_id.clone()} class="cds--label">{ t("Websites besides GitHub, one on each line") }</label>
                    <textarea id={list_id} class="cds--text-area" rows="4" spellcheck="false" placeholder={"registry.npmjs.org\n*.example.com"} aria-describedby={about.clone()} value={typed.get()} oninput={edit} />
                    <div id={about} class="cds--form__helper-text">{ t("*.example.com covers everything below example.com, not the name itself. Ports 80 and 443; add another one as in example.com:8443. GitHub’s own websites are always open; they include *.blob.core.windows.net, which others can use too.") }</div>
                </div>
            }
        </div>
    }
}

fn site_list(text: &str) -> String {
    let names: Vec<String> = text.split(|c: char| c.is_whitespace() || c == ',').filter(|name| !name.is_empty()).map(str::to_lowercase).collect();
    format!("sites:{}", names.join(","))
}

#[derive(Properties, PartialEq)]
pub struct JobSettingsFieldsProps {
    pub id: AttrValue,
    pub value: JobSettings,
    pub onchange: Callback<JobSettings>,
    /// The operating system of the runner's computer.
    pub os: AttrValue,
}

#[component]
pub fn JobSettingsFields(props: &JobSettingsFieldsProps) -> Html {
    let add = use_node_ref(); // takes the focus of a removed row
    let (id, value, limits) = (&props.id, &props.value, ["linux", "windows"].contains(&&*props.os));
    let edit = |change: fn(&mut JobSettings, usize, String), index: usize| {
        let (value, onchange) = (value.clone(), props.onchange.clone());
        move |text: String| {
            let mut value = value.clone();
            change(&mut value, index, text);
            onchange.emit(value);
        }
    };
    let help = |text: &'static str| if limits { text } else { t("Needs Linux or Windows.") };
    let row = |index: usize| {
        let remove = {
            let (add, change) = (add.clone(), edit(|value, index, _| drop(value.env.remove(index)), index));
            move |_| {
                change(String::new());
                focus(&add);
            }
        };
        let (name, text) = value.env[index].clone();
        html! {
            <div class="form-row" key={index}>
                <div class="field"><TextInput id={format!("{id}-env-name-{index}")} label={tr!("Variable {0} name", index + 1)} placeholder="HTTPS_PROXY" max={100} invalid={value.env_problem(index)}
                    helper={if name.trim().is_empty() { t("Enter a name, or remove this variable.") } else { "" }} value={name} onchange={edit(|value, index, text| value.env[index].0 = text, index)} /></div>
                <div class="field"><TextInput id={format!("{id}-env-value-{index}")} label={tr!("Variable {0} value", index + 1)} placeholder="http://proxy.example:3128" max={4096} value={text}
                    onchange={edit(|value, index, text| value.env[index].1 = text, index)} /></div>
                <Button kind="ghost" size="md" onclick={remove}>{ tr!("Remove variable {0}", index + 1) }</Button>
            </div>
        }
    };
    let append = edit(|value, _, _| value.env.push(Default::default()), 0);
    html! {
        <>
            <fieldset class="stack-tight">
                <legend class="cds--label">{ t("Variables for every job, such as a proxy") }</legend>
                <>{ for (0..value.env.len()).map(row) }</>
                <div><Button node={add.clone()} kind="tertiary" size="sm" disabled={value.env.len() >= MAX_ENV} onclick={move |_| append(String::new())}>{ t("Add variable") }</Button></div>
                <p class="description">{ t("HTTPS_PROXY, HTTP_PROXY and NO_PROXY are also used by the runner itself. Values are kept in plain text and every job can read them: put secrets in GitHub’s secrets.") }</p>
            </fieldset>
            <fieldset class="stack-tight">
                <legend class="cds--label">{ t("Limits for the runner and its jobs together") }</legend>
                <div class="form-row">
                    <div class="field"><TextInput id={format!("{id}-cpus")} label={t("Most processors")} mode="decimal" placeholder={t("No limit")} value={value.cpus.clone()} disabled={!limits} helper={help(t("Such as 1.5."))}
                        invalid={limit_problem(&value.cpus, 0.1)} onchange={edit(|value, _, text| value.cpus = text, 0)} /></div>
                    <div class="field"><TextInput id={format!("{id}-memory")} label={t("Most memory in GiB")} mode="decimal" placeholder={t("No limit")} value={value.memory.clone()} disabled={!limits} helper={help(if props.os == "windows" { t("A job that needs more gets an error.") } else { t("A job that needs more is ended.") })}
                        invalid={limit_problem(&value.memory, 0.5)} onchange={edit(|value, _, text| value.memory = text, 0)} /></div>
                </div>
                if props.os == "linux" { <p class="description">{ t("Containers of the runner’s own Docker count too. Those of the computer’s own Docker are not limited.") }</p> }
            </fieldset>
        </>
    }
}

#[derive(Properties, PartialEq)]
pub struct RegisterRunnerProps {
    pub runner: LocalRunner,
    pub account: AttrValue,
    /// Whether it is done, else whether something changed.
    pub onclose: Callback<(bool, bool)>,
}

/// GitHub deletes a runner that stays offline for long; this registers it again and keeps everything else.
#[component]
pub fn RegisterRunner(props: &RegisterRunnerProps) -> Html {
    let (name, target) = (props.runner.name().to_owned(), props.runner.target().clone());
    let plan = use_d::<Option<Vec<ReviewItem>>>();
    let token = use_d::<String>();
    let force = use_d::<bool>();
    let busy = use_d::<bool>();
    let error = use_d::<String>();
    let steps = use_progress(&name);
    let account = props.account.clone();
    let risky = props.runner.job_at_risk() || needs_force(&error.get()) || force.get();
    let url = format!("{}/new", target.settings_url());
    use_live(name.clone(), move |name, live| {
        let asked = plan_runner_register(name);
        go(async move {
            match asked.await {
                _ if !live.on() => {}
                Ok(items) => plan.set(Some(items)),
                Err(failure) => error.set(failure),
            }
        });
    });
    let submit = {
        let (name, account, onclose) = (name.clone(), account.clone(), props.onclose.clone());
        move |()| {
            let secret = token.get();
            token.quiet(String::new());
            error.quiet(String::new());
            steps.quiet(Vec::new());
            busy.set(true);
            let asked = register_runner(&name, &account, if account.is_empty() { secret.trim() } else { "" }, force.get());
            let onclose = onclose.clone();
            go(async move {
                match asked.await {
                    Ok(_) => onclose.emit((true, false)),
                    Err(failure) => {
                        busy.quiet(false);
                        error.set(failure);
                    }
                }
            });
        }
    };
    let close = {
        let onclose = props.onclose.clone();
        move |()| if !busy.get() { onclose.emit((false, !steps.get().is_empty())) }
    };
    let page = url.clone();
    html! {
        <Dialog scrolling=true danger={force.get()} heading={tr!("Register {0} again{1}", name, on_computer())} label={target.name.clone()} primary={t("Register again")}
            disabled={busy.get() || plan.get().is_none() || (account.is_empty() && token.get().trim().is_empty()) || (risky && !force.get())} onclose={close} onsubmit={submit}>
            <div class="stack">
                <p>{ tr!("For a runner GitHub no longer has. GitHub deletes one that stays offline for long, and an administrator can delete it there. {0}", authorizes()) }</p>
                if let Some(items) = plan.get() { { plan_list(&items, t("What this changes")) } }
                if account.is_empty() {
                    <p>{ t("Open ") }<button type="button" class="link-button" onclick={move |_| open(&page)}>{ url }</button>{ t(" and copy the value after ") }<code>{ "--token" }</code>{ t(". It works for one hour and is never saved.") }</p>
                    <PasswordInput id="register-token" label={t("Registration token")} value={token.get()} disabled={busy.get()} onchange={move |value| token.set(value)} first=true />
                }
                if risky { <Checkbox id="register-force" label={t("Cancel a running job and register now")} checked={force.get()} disabled={busy.get()} onchange={move |on| force.set(on)} /> }
                if busy.get() && steps.get().is_empty() { { loading(t("Working…")) } }
                { step_list(&steps.get(), t("Registration progress")) }
                <ErrorNotice error={error.get()} title={t("It isn’t registered yet")} />
            </div>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn websites_become_one_setting() {
        assert_eq!(site_list(" Registry.npmjs.org\n\n*.example.com, a.b:8443 "), "sites:registry.npmjs.org,*.example.com,a.b:8443");
        assert_eq!(outbound_text(&site_list("a.b c.d")), "This computer, GitHub and a.b, c.d");
        assert_eq!(outbound_text(&site_list("")), "This computer and GitHub only");
    }

    #[test]
    fn job_settings_go_into_a_request_and_back() {
        let settings = JobSettings { env: vec![(" NO_PROXY ".into(), "localhost".into())], cpus: "1.5".into(), memory: "0.5".into() };
        let mut request = RunnerRequest::default();
        settings.put_in(&mut request);
        assert_eq!((request.cpu_percent, request.memory_mb), (Some(150), Some(512)));
        assert_eq!(JobSettings::of(&request), JobSettings { env: vec![("NO_PROXY".into(), "localhost".into())], ..settings.clone() });
        assert!(settings.valid());
        JobSettings::default().put_in(&mut request);
        assert_eq!(request, RunnerRequest::default());
    }

    #[test]
    fn names_the_runner_sets_and_bad_limits_are_refused() {
        let problem = |name: &str| JobSettings { env: vec![(name.into(), String::new())], ..Default::default() }.env_problem(0);
        assert!(["path", "GITHUB_X", "runner_y"].iter().all(|name| problem(name).starts_with("The runner")));
        assert!(["9A", "A-B", "a b"].iter().all(|name| problem(name).starts_with("Use letters")));
        assert_eq!(problem("PATHS"), "");
        let twice = JobSettings { env: vec![("A".into(), String::new()), ("A ".into(), String::new())], ..Default::default() };
        assert_eq!((twice.env_problem(0), twice.env_problem(1)), ("", "This name is already in the list."));
        assert!(!limit_problem("0.05", 0.1).is_empty() && !limit_problem("inf", 0.1).is_empty() && limit_problem(" ", 0.1).is_empty());
    }
}
