//! What a change does about a running job, the variables and limits of jobs, and registering a runner again.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::Value;
use yew::prelude::*;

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
    let mut items = vec![button("wait", "Wait until the job finishes, then go ahead".into()), button("cancel", props.cancel.clone())];
    items[0].1.disabled = !props.can_wait;
    if !props.leave.is_empty() {
        items.insert(0, button("leave", props.leave.clone()));
    }
    html! { <RadioGroup legend="If a job is running" name={props.id.clone()} value={props.value.clone()} disabled={props.disabled} onchange={props.onchange.clone()} {items} /> }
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
        if answer.is_err() && self.call.stopped.get() { Err("Stopped waiting for the job.".into()) } else { answer }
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
    if text.trim().is_empty() || number(text).is_some_and(|number| number >= least) { String::new() } else { format!("Enter a number from {least}, or leave it empty.") }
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
            return "The runner sets this one itself.";
        }
        if name.starts_with(|first: char| first.is_ascii_digit()) || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
            return "Use letters, digits and underscores, not starting with a digit.";
        }
        let first = self.env.iter().position(|(other, _)| other.trim() == name);
        if !name.is_empty() && first != Some(index) { "This name is already in the list." } else { "" }
    }

    pub fn valid(&self) -> bool {
        (0..self.env.len()).all(|index| !self.env[index].0.trim().is_empty() && self.env_problem(index).is_empty())
            && limit_problem(&self.cpus, 0.1).is_empty()
            && limit_problem(&self.memory, 0.5).is_empty()
    }
}

#[derive(Properties, PartialEq)]
pub struct JobSettingsFieldsProps {
    pub id: AttrValue,
    pub value: JobSettings,
    pub onchange: Callback<JobSettings>,
    pub linux: bool,
}

#[component]
pub fn JobSettingsFields(props: &JobSettingsFieldsProps) -> Html {
    let add = use_node_ref(); // takes the focus of a removed row
    let (id, value, linux) = (&props.id, &props.value, props.linux);
    let edit = |change: fn(&mut JobSettings, usize, String), index: usize| {
        let (value, onchange) = (value.clone(), props.onchange.clone());
        move |text: String| {
            let mut value = value.clone();
            change(&mut value, index, text);
            onchange.emit(value);
        }
    };
    let help = |text: &'static str| if linux { text } else { "Needs Linux." };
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
                <div class="field"><TextInput id={format!("{id}-env-name-{index}")} label={format!("Variable {} name", index + 1)} placeholder="HTTPS_PROXY" max={100} invalid={value.env_problem(index)}
                    helper={if name.trim().is_empty() { "Enter a name, or remove this variable." } else { "" }} value={name} onchange={edit(|value, index, text| value.env[index].0 = text, index)} /></div>
                <div class="field"><TextInput id={format!("{id}-env-value-{index}")} label={format!("Variable {} value", index + 1)} placeholder="http://proxy.example:3128" max={4096} value={text}
                    onchange={edit(|value, index, text| value.env[index].1 = text, index)} /></div>
                <Button kind="ghost" size="md" onclick={remove}>{ format!("Remove variable {}", index + 1) }</Button>
            </div>
        }
    };
    let append = edit(|value, _, _| value.env.push(Default::default()), 0);
    html! {
        <>
            <fieldset class="stack-tight">
                <legend class="cds--label">{ "Variables for every job, such as a proxy" }</legend>
                <>{ for (0..value.env.len()).map(row) }</>
                <div><Button node={add.clone()} kind="tertiary" size="sm" disabled={value.env.len() >= MAX_ENV} onclick={move |_| append(String::new())}>{ "Add variable" }</Button></div>
                <p class="description">{ "HTTPS_PROXY, HTTP_PROXY and NO_PROXY are also used by the runner itself. Values are kept in plain text and every job can read them: put secrets in GitHub’s secrets." }</p>
            </fieldset>
            <fieldset class="stack-tight">
                <legend class="cds--label">{ "Limits for the runner and its jobs together" }</legend>
                <div class="form-row">
                    <div class="field"><TextInput id={format!("{id}-cpus")} label="Most processors" mode="decimal" placeholder="No limit" value={value.cpus.clone()} disabled={!linux} helper={help("Such as 1.5.")}
                        invalid={limit_problem(&value.cpus, 0.1)} onchange={edit(|value, _, text| value.cpus = text, 0)} /></div>
                    <div class="field"><TextInput id={format!("{id}-memory")} label="Most memory in GiB" mode="decimal" placeholder="No limit" value={value.memory.clone()} disabled={!linux} helper={help("A job that needs more is ended.")}
                        invalid={limit_problem(&value.memory, 0.5)} onchange={edit(|value, _, text| value.memory = text, 0)} /></div>
                </div>
                if linux { <p class="description">{ "Docker containers run outside the runner’s service and are not limited." }</p> }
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
        <Dialog scrolling=true danger={force.get()} heading={format!("Register {name} again{}", on_computer())} label={target.name.clone()} primary="Register again"
            disabled={busy.get() || plan.get().is_none() || (account.is_empty() && token.get().trim().is_empty()) || (risky && !force.get())} onclose={close} onsubmit={submit}>
            <div class="stack">
                <p>{ format!("For a runner GitHub no longer has. GitHub deletes one that stays offline for long, and an administrator can delete it there. {}", authorizes()) }</p>
                if let Some(items) = plan.get() { { plan_list(&items, "What this changes") } }
                if account.is_empty() {
                    <p>{ "Open " }<button type="button" class="link-button" onclick={move |_| open(&page)}>{ url }</button>{ " and copy the value after " }<code>{ "--token" }</code>{ ". It works for one hour and is never saved." }</p>
                    <PasswordInput id="register-token" label="Registration token" value={token.get()} disabled={busy.get()} onchange={move |value| token.set(value)} first=true />
                }
                if risky { <Checkbox id="register-force" label="Cancel a running job and register now" checked={force.get()} disabled={busy.get()} onchange={move |on| force.set(on)} /> }
                if busy.get() && steps.get().is_empty() { { loading("Working…") } }
                { step_list(&steps.get(), "Registration progress") }
                <ErrorNotice error={error.get()} title="It isn’t registered yet" />
            </div>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
