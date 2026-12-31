//! The dialogs that change one runner, or several at once.

use std::future::{Future, IntoFuture};
use std::pin::Pin;

use futures_util::future::join_all;
use serde_json::Value;
use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::care::*;
use crate::overlay::*;
use crate::runners::{installed_version, newer};
use crate::settings::label_list;
use crate::setup::waiting_text;
use crate::shared::*;
use crate::state::*;

pub fn count_of(count: usize, word: &'static str) -> String {
    match t(word) {
        own if own == word => format!("{count} {word}{}", if count == 1 { "" } else { "s" }),
        own => format!("{count} {own}"), // Bangla has no plural after a number
    }
}

fn accounts_then_token(profiles: &[Account]) -> Vec<Choice> {
    profiles.iter().map(|item| choice(item.id.clone(), item.label())).chain([choice("", t("A removal token I paste"))]).collect()
}

fn link(url: &str) -> Html {
    let page = url.to_owned();
    html! { <button type="button" class="link-button" onclick={move |_| open(&page)}>{ url.to_owned() }</button> }
}

#[derive(Properties, PartialEq)]
pub struct RemoveRunnerProps {
    pub runner: LocalRunner,
    pub profiles: Vec<Account>,
    /// Whether something changed, and whether the runner is gone.
    pub onclose: Callback<(bool, bool)>,
}

#[component]
pub fn RemoveRunner(props: &RemoveRunnerProps) -> Html {
    let (runner, record) = (&props.runner, &props.runner.record);
    let name = runner.name().to_owned();
    let (legacy, damaged) = (runner.legacy(), runner.damaged());
    let options = use_s(|| RemoveOptions { unregister: record.registered && !legacy, force: damaged, ..RemoveOptions::default() });
    let left = use_d::<Vec<String>>();
    let account = use_s(|| props.profiles.iter().find(|item| item.default).or(props.profiles.first()).map(|item| item.id.clone()).unwrap_or_default());
    let token = use_d::<String>();
    let working = use_d::<bool>();
    let done = use_d::<bool>();
    let error = use_d::<String>();
    let steps = use_progress(&name);
    let plan = use_d::<Option<Vec<ReviewItem>>>();
    let dialog = use_node_ref();
    use_live((name.clone(), options.get()), move |(name, options), live| {
        let asked = plan_runner_removal(name, options);
        go(async move {
            let read = asked.await.ok();
            if live.on() {
                plan.set(read);
            }
        });
    });
    let url = runner.target().settings_url();
    let remove = {
        let name = name.clone();
        move |options: RemoveOptions| {
            let secret = token.get().trim().to_owned();
            token.quiet(String::new());
            error.quiet(String::new());
            steps.quiet(Vec::new());
            working.set(true);
            let asked = remove_runner(&name, &options, if options.unregister { account.get() } else { String::new() }.as_str(), &secret);
            go(async move {
                let answer = asked.await;
                working.quiet(false);
                match answer {
                    Ok(result) => {
                        left.quiet(result.left);
                        done.set(true);
                    }
                    Err(failure) => error.set(failure),
                }
            });
        }
    };
    let now = options.get();
    let (busy, finished) = (working.get(), done.get());
    let ready = !now.unregister || now.force || !account.get().is_empty() || !token.get().trim().is_empty();
    let set = |change: fn(&mut RemoveOptions, bool)| move |on: bool| options.change(|options| change(options, on));
    let forced = {
        let (dialog, remove) = (dialog.clone(), remove.clone());
        move |_| {
            focus_dialog(&dialog);
            options.quiet(RemoveOptions { force: true, ..options.get() });
            remove(options.get());
        }
    };
    let (closing, submitting) = (props.onclose.clone(), props.onclose.clone());
    let r = &record.request;
    html! {
        <Dialog node={dialog} danger=true scrolling=true heading={tr!("Remove {0}{1}", name, on_computer())} label={r.target.name.clone()} primary={if finished { t("Done") } else { t("Remove runner") }}
            disabled={busy || (!finished && !ready)} secondary={if finished || busy { "" } else { t("Cancel") }}
            onclose={move |()| if !busy { closing.emit((finished || !steps.get().is_empty(), finished)) }}
            onsubmit={move |()| if finished { submitting.emit((true, true)) } else { remove(options.get()) }}>
            <div class="stack">
                if !finished {
                    <p>{ tr!("Removes the runner from {0}: its service stops and is uninstalled, the folder and Docker access setup added is revoked, and the runner files are deleted. To pause instead, close this and choose Stop or Don’t start at boot.", here()) }</p>
                    if damaged { { notice("warning", t("Its record is damaged"), t("Only its service and files can be removed. Its user, work folder, folder access and GitHub registration are unknown and stay.")) } }
                    if runner.job_at_risk() { { notice("warning", if runner.service.busy { t("A job is running") } else { t("The job state is unknown") }, t("Removal is refused unless you force it, which cancels the job.")) } }
                    <Checkbox id="remove-force" label={t("Force: cancel a running job and go on if a step fails")} checked={now.force} disabled={damaged} helper={t("What can’t be undone is listed afterwards.")} onchange={set(|options, on| options.force = on)} />
                    if !damaged {
                        <Checkbox id="remove-unregister" label={t("Also remove it from GitHub")} disabled={!record.registered || legacy} checked={now.unregister} onchange={set(|options, on| options.unregister = on)}
                            helper={if legacy { t("Its registration is on a GitHub Enterprise target this version doesn’t contact. Remove it here, then delete it on that host’s runner settings page.") }
                                else if record.registered { t("Unregisters it, so GitHub stops listing it. If you don’t, GitHub keeps it as offline until you delete it there.") } else { t("It isn’t registered.") }} />
                        if now.unregister && !props.profiles.is_empty() { <Select id="remove-account" label={t("Unregister with")} value={account.get()} items={accounts_then_token(&props.profiles)} onchange={move |value| account.set(value)} /> }
                        if now.unregister && account.get().is_empty() {
                            <p>{ t("Open ") }{ link(&url) }{ t(", choose the runner, Remove, and copy the removal token.") }</p>
                            <PasswordInput id="remove-token" label={t("Removal token")} value={token.get()} onchange={move |value| token.set(value)} />
                        }
                        <Checkbox id="remove-workspace" label={tr!("Delete the work folder {0}", r.workspace.as_deref().unwrap_or_default()).trim().to_owned()} disabled={!record.workspace_created} checked={now.delete_workspace}
                            helper={if record.workspace_created { t("Setup created it; its contents are deleted.") } else { t("It existed before setup, so it’s kept.") }} onchange={set(|options, on| options.delete_workspace = on)} />
                        <Checkbox id="remove-user" label={tr!("Delete the user {0}", r.user)} disabled={!record.user_created} checked={now.delete_user}
                            helper={if record.user_created { t("Setup created it; its home folder is deleted too.") } else { t("It existed before setup, so it’s kept.") }} onchange={set(|options, on| options.delete_user = on)} />
                    }
                    if let Some(plan) = plan.get() { { plan_list(&plan, t("What removal changes")) } }
                }
                if busy && steps.get().is_empty() { { loading(waiting_text()) } }
                { step_list(&steps.get(), t("Removal progress")) }
                if finished { <p role="status" class="feedback">{ t("Removed.") }</p> }
                if finished && !left.get().is_empty() { { notice("warning", t("Left behind"), left.get().join(" · ")) } }
                <ErrorNotice error={error.get()} title={t("Removal didn’t finish")} />
                if !error.get().is_empty() && !now.force {
                    <div>
                        <p>{ t("You can force it: a running job is cancelled, steps that fail are skipped and listed, and the runner is no longer managed here.") }</p>
                        <Button size="sm" kind="danger--tertiary" disabled={busy} onclick={forced}>{ t("Force removal") }</Button>
                    </div>
                }
            </div>
        </Dialog>
    }
}

#[derive(Properties, PartialEq)]
pub struct RenameRunnerProps {
    pub runner: LocalRunner,
    pub account: AttrValue,
    /// The name it has now, or none when nothing changed, and what went wrong.
    pub onclose: Callback<(Option<String>, String)>,
}

/// GitHub can't rename a runner: it is registered again under the new name, and its files, user and access stay.
#[component]
pub fn RenameRunner(props: &RenameRunnerProps) -> Html {
    let record = &props.runner.record;
    let name = props.runner.name().to_owned();
    let to = use_s(|| name.clone());
    let plan = use_d::<Option<Vec<ReviewItem>>>();
    let registration = use_d::<String>();
    let removal = use_d::<String>();
    let force = use_d::<bool>();
    let busy = use_d::<bool>();
    let error = use_d::<String>();
    let steps = use_progress(&name);
    let offline = props.account.is_empty();
    let paste_registration = offline && !record.request.is_jit();
    let paste_removal = offline && record.registered;
    let url = props.runner.target().settings_url();
    let moved = renamed_to(&error.get()); // it has the new name, but its setup did not finish
    // After a failure the runner may already have its new name, so the list is read again.
    let close = {
        let (name, onclose) = (name.clone(), props.onclose.clone());
        move || match renamed_to(&error.get()) {
            Some(moved) => onclose.emit((Some(moved), error.get())),
            None => onclose.emit(((!steps.get().is_empty()).then(|| name.clone()), String::new())),
        }
    };
    let submit = {
        let (name, account, onclose) = (name.clone(), props.account.clone(), props.onclose.clone());
        move || {
            let (name, account, onclose, wanted) = (name.clone(), account.clone(), onclose.clone(), to.get());
            let review = plan.get().is_none();
            error.quiet(String::new());
            busy.set(true);
            go(async move {
                let work = async {
                    if review {
                        plan.quiet(Some(plan_runner_rename(&name, &wanted).await?));
                        return Ok(());
                    }
                    steps.quiet(Vec::new());
                    let (registration_token, removal_token) = (registration.get(), removal.get());
                    registration.quiet(String::new());
                    removal.set(String::new());
                    rename_runner(&name, &wanted, &account, registration_token.trim(), removal_token.trim(), force.get()).await?;
                    onclose.emit((Some(wanted), String::new()));
                    Ok(())
                };
                let answer: Answer<()> = work.await;
                busy.quiet(false);
                error.set(answer.err().unwrap_or_default());
            });
        }
    };
    let given = |token: S<String>| !token.get().trim().is_empty();
    let ready = if plan.get().is_some() {
        (!paste_registration || given(registration)) && (!paste_removal || given(removal) || force.get()) && (!props.runner.job_at_risk() || force.get())
    } else {
        !to.get().is_empty() && to.get() != name
    };
    let is_moved = moved.is_some();
    let closing = close.clone();
    html! {
        <Dialog scrolling=true danger={force.get()} heading={tr!("Rename {0}{1}", name, on_computer())} label={record.request.target.name.clone()} primary={if is_moved { t("Close") } else if plan.get().is_some() { t("Rename runner") } else { t("Review") }}
            secondary={if is_moved { "" } else { t("Cancel") }} disabled={busy.get() || (!is_moved && !ready)} onclose={move |()| if !busy.get() { closing() }} onsubmit={move |()| if is_moved { close() } else { submit() }}>
            <div class="stack">
                <TextInput id="rename-to" label={t("New name")} helper={t("Letters, digits, dot, dash or underscore. GitHub shows this name.")} value={to.get()} disabled={busy.get() || is_moved} first=true
                    onchange={move |value: String| { plan.quiet(None); to.set(value.trim().into()); }} />
                if let Some(plan) = plan.get() {
                    { plan_list(&plan, t("What this changes")) }
                    if paste_registration || paste_removal { <p>{ t("Without an account, copy the tokens from ") }{ link(&url) }{ t(". They work for one hour and are never saved.") }</p> }
                    if paste_registration { <PasswordInput id="rename-registration" label={t("Registration token")} helper={t("From New self-hosted runner.")} value={registration.get()} onchange={move |value| registration.set(value)} /> }
                    if paste_removal { <PasswordInput id="rename-removal" label={t("Removal token")} helper={t("From the runner’s page, Remove.")} value={removal.get()} onchange={move |value| removal.set(value)} /> }
                    <Checkbox id="rename-force" label={t("Force: cancel a running job, and go on if GitHub keeps the old name")} checked={force.get()} disabled={busy.get()} onchange={move |on| force.set(on)} />
                }
                if busy.get() && steps.get().is_empty() { { loading(if plan.get().is_some() { waiting_text() } else { t("Checking…").into() }) } }
                { step_list(&steps.get(), t("Rename progress")) }
                <ErrorNotice error={error.get()} title={if plan.get().is_some() { t("The rename didn’t finish") } else { t("Choose another name") }} />
            </div>
        </Dialog>
    }
}

#[derive(Properties, PartialEq)]
pub struct EditLabelsProps {
    pub runner: LocalRunner,
    pub copies: Vec<LocalRunner>,
    pub account: AttrValue,
    pub onclose: Callback<()>,
}

#[component]
pub fn EditLabels(props: &EditLabelsProps) -> Html {
    let known = props.runner.github.as_ref().map(|github| github.labels.clone()).unwrap_or_default();
    let names = |built_in: bool| known.iter().filter(|label| (label.r#type == "read-only") == built_in).map(|label| label.name.clone()).collect::<Vec<_>>().join(", ");
    let built_in = Some(names(true)).filter(|names| !names.is_empty()).unwrap_or_else(|| t("self-hosted, operating system and architecture").into());
    let value = use_s(|| names(false));
    let working = use_d::<bool>();
    let error = use_d::<String>();
    let (copies, names_too): (Vec<i64>, Vec<String>) = props.copies.iter().filter_map(|copy| Some((copy.github.as_ref()?.id, copy.name().to_owned()))).unzip();
    let unknown: Vec<&str> = props.copies.iter().filter(|copy| copy.github.is_none()).map(|copy| copy.name()).collect();
    let save = {
        let (account, target, onclose, id) = (props.account.clone(), props.runner.target().clone(), props.onclose.clone(), props.runner.github.as_ref().map(|github| github.id));
        move |()| {
            let Some(id) = id else { return };
            error.quiet(String::new());
            working.set(true);
            let labels = label_list(&value.get());
            let asked: Vec<_> = copies.iter().copied().chain([id]).map(|id| set_runner_labels(&account, &target.scope, &target.name, &id.to_string(), &labels)).collect();
            let onclose = onclose.clone();
            go(async move {
                let answer = join_all(asked.into_iter().map(IntoFuture::into_future)).await.into_iter().collect::<Answer<Vec<_>>>();
                working.quiet(false);
                match answer {
                    Ok(_) => onclose.emit(()),
                    Err(failure) => error.set(failure),
                }
            });
        }
    };
    html! {
        <Dialog size="sm" heading={tr!("Labels for {0}", props.runner.name())} primary={t("Save labels")} disabled={working.get() || !unknown.is_empty()} onclose={props.onclose.clone()} onsubmit={save}>
            <div class="stack">
                <p>{ tr!("Built-in labels stay: {0}.", built_in) }</p>
                if !unknown.is_empty() { <ErrorNotice error={tr!("GitHub did not report its copies {0}, so their labels can’t change now. Refresh the list, or register them again.", unknown.join(", "))} /> }
                if !names_too.is_empty() { <p>{ tr!("Its copies {0} get them too.", names_too.join(", ")) }</p> }
                <TextInput id="runner-custom-labels" label={t("Custom labels")} helper={t("Comma separated. Takes effect immediately; no re-registration needed.")} value={value.get()} onchange={move |text| value.set(text)} first=true />
                <ErrorNotice error={error.get()} />
            </div>
        </Dialog>
    }
}

/// What a change left behind, once it is done.
pub type Work = Pin<Box<dyn Future<Output = Answer<Vec<String>>>>>;

/// One runner's part of a batch.
#[derive(Clone, PartialEq)]
pub struct BatchTask {
    pub name: String,
    /// Does it, by force when asked.
    pub run: Callback<bool, Work>,
    /// Whether force is offered after it failed.
    pub force: bool,
}

pub fn batch_task<T: 'static>(name: impl Into<String>, force: bool, run: impl Fn(bool) -> Call<T> + 'static, left: fn(T) -> Vec<String>) -> BatchTask {
    let run = move |force| -> Work {
        let asked = run(force);
        Box::pin(async move { asked.await.map(left) })
    };
    BatchTask { name: name.into(), run: Callback::from(run), force }
}

/// One line of a list of results, and why it failed or what it left.
fn result_row(index: usize, name: &str, error: &str, done: Html) -> Html {
    html! {
        <div key={index} class="details-row"><dt>{ name.to_owned() }</dt>
            <dd>if error.is_empty() { { done } } else { <LongText><strong class="risk">{ t("Failed") }</strong>{ format!(" · {error}") }</LongText> }</dd></div>
    }
}

#[derive(Properties, PartialEq)]
pub struct BatchDialogProps {
    pub heading: AttrValue,
    pub button: AttrValue,
    #[prop_or_default]
    pub danger: bool,
    #[prop_or(true)]
    pub ready: bool,
    pub tasks: Vec<BatchTask>,
    /// Whether something may have changed.
    pub onclose: Callback<bool>,
    pub children: Html,
}

/// The same change on several runners, one after the other: each reports its own result, and one failure doesn't stop
/// the rest.
#[component]
pub fn BatchDialog(props: &BatchDialogProps) -> Html {
    let results = use_d::<Vec<(String, String, String)>>(); // its name, error and what it left
    let forced = use_d::<bool>();
    let state = use_d::<&'static str>(); // busy or done, once started
    let dialog = use_node_ref();
    async fn attempt(task: &BatchTask, force: bool) -> (String, String, String) {
        match task.run.emit(force).await {
            Ok(left) => (task.name.clone(), String::new(), left.join("; ")),
            Err(failure) => (task.name.clone(), failure, String::new()),
        }
    }
    let apply = {
        let tasks = props.tasks.clone();
        move || {
            let tasks = tasks.clone();
            state.set("busy");
            go(async move {
                for task in &tasks {
                    let result = attempt(task, false).await;
                    results.change(|all| all.push(result));
                }
                state.set("done");
            });
        }
    };
    let failed: Vec<usize> = results.get().iter().enumerate().filter(|(index, (_, error, _))| !error.is_empty() && props.tasks.get(*index).is_some_and(|task| task.force)).map(|(index, _)| index).collect();
    let force_failed = {
        let (tasks, failed, dialog) = (props.tasks.clone(), failed.clone(), dialog.clone());
        move |_| {
            focus_dialog(&dialog);
            let (tasks, failed) = (tasks.clone(), failed.clone());
            forced.quiet(true);
            state.set("busy");
            go(async move {
                for index in failed {
                    let result = attempt(&tasks[index], true).await;
                    results.change(|all| all[index] = result);
                }
                state.set("done");
            });
        }
    };
    let (now, count) = (state.get(), props.tasks.len());
    let (closing, submitting) = (props.onclose.clone(), props.onclose.clone());
    html! {
        <Dialog node={dialog} size="sm" danger={props.danger && now != "done"} scrolling={count > 8} heading={props.heading.clone()} primary={if now == "done" { t("Done").into() } else { props.button.clone() }}
            secondary={if now.is_empty() { t("Cancel") } else { "" }} disabled={now == "busy" || (now.is_empty() && (!props.ready || count == 0))}
            onclose={move |()| if state.get() != "busy" { closing.emit(state.get() == "done") }} onsubmit={move |()| if now == "done" { submitting.emit(true) } else { apply() }}>
            <div class="stack">
                if now.is_empty() { { props.children.clone() } }
                if !results.get().is_empty() {
                    <div role="status" aria-label={t("Results")}><dl class="details-list">
                        { for results.get().iter().enumerate().map(|(index, (name, error, left))| result_row(index, name, error, if left.is_empty() { html! { t("Done") } } else { html! { <LongText>{ tr!("Done · left behind: {0}", left) }</LongText> } })) }
                    </dl></div>
                }
                if now == "done" && !failed.is_empty() && !forced.get() {
                    <div>
                        <p>{ t("You can force these: running jobs are cancelled and steps that fail are skipped and listed.") }</p>
                        <Button size="sm" kind="danger--tertiary" onclick={force_failed}>{ tr!("Force the {0} that failed", failed.len()) }</Button>
                    </div>
                }
                if now == "busy" { { loading(if forced.get() { t("Forcing…").into() } else { tr!("{0} of {1} finished…", results.get().len(), count) }) } }
            </div>
        </Dialog>
    }
}

/// A runner whose labels change on GitHub.
#[derive(Clone, Default, PartialEq)]
pub struct LabelTarget {
    pub id: String,
    pub name: String,
    pub scope: String,
    pub target: String,
    pub labels: Vec<Label>,
}

/// Its own labels without the removed ones, then the added ones, each once. Built-in labels aren't sent.
fn changed_labels(labels: &[Label], add: &[String], remove: &[String]) -> Vec<String> {
    let removed: Vec<String> = remove.iter().map(|name| name.to_lowercase()).collect();
    let kept = labels.iter().filter(|label| label.r#type != "read-only" && !removed.contains(&label.name.to_lowercase())).map(|label| label.name.clone());
    let mut all = Vec::new();
    for name in kept.chain(add.iter().cloned()) {
        if !all.contains(&name) {
            all.push(name);
        }
    }
    all
}

#[derive(Properties, PartialEq)]
pub struct BulkLabelsProps {
    pub runners: Vec<LabelTarget>,
    #[prop_or_default]
    pub skipped: Vec<String>,
    pub account: AttrValue,
    pub onclose: Callback<bool>,
}

#[component]
pub fn BulkLabels(props: &BulkLabelsProps) -> Html {
    let add = use_d::<String>();
    let remove = use_d::<String>();
    let (added, removed) = (label_list(&add.get()), label_list(&remove.get()));
    let tasks: Vec<BatchTask> = props.runners.iter().map(|runner| {
        let (labels, account, of) = (changed_labels(&runner.labels, &added, &removed), props.account.clone(), runner.clone());
        batch_task(runner.name.clone(), false, move |_| set_runner_labels(&account, &of.scope, &of.target, &of.id, &labels), |_| Vec::new())
    }).collect();
    let names: Vec<&str> = props.runners.iter().map(|runner| runner.name.as_str()).collect();
    html! {
        <BatchDialog heading={tr!("Labels: {0}", count_of(names.len(), "runner"))} button={t("Save labels")} ready={!added.is_empty() || !removed.is_empty()} {tasks} onclose={props.onclose.clone()}>
            <p>{ names.join(", ") }</p>
            if !props.skipped.is_empty() { <p>{ tr!("Left unchanged, because the chosen account can’t change them on GitHub: {0}.", props.skipped.join(", ")) }</p> }
            <TextInput id="bulk-labels-add" label={t("Labels to add")} helper={t("Comma separated. Their other labels stay.")} value={add.get()} onchange={move |text| add.set(text)} first=true />
            <TextInput id="bulk-labels-remove" label={t("Labels to remove")} helper={t("Built-in labels always stay.")} value={remove.get()} onchange={move |text| remove.set(text)} />
        </BatchDialog>
    }
}

#[derive(Properties, PartialEq)]
pub struct BulkRemoveProps {
    pub runners: Vec<LocalRunner>,
    pub account: AttrValue,
    pub onclose: Callback<bool>,
}

#[component]
pub fn BulkRemove(props: &BulkRemoveProps) -> Html {
    let offline = props.account.is_empty();
    let unregister = use_s(|| !offline);
    let workspace = use_d::<bool>();
    let users = use_d::<bool>();
    let force = use_d::<bool>();
    let forcing = force.get();
    let tasks: Vec<BatchTask> = props.runners.iter().map(|runner| {
        let record = &runner.record;
        let options = RemoveOptions {
            unregister: unregister.get() && record.registered && !runner.legacy(),
            delete_workspace: workspace.get() && record.workspace_created,
            delete_user: users.get() && record.user_created,
            force: forcing,
        };
        let (name, account) = (runner.name().to_owned(), if options.unregister { props.account.clone() } else { AttrValue::default() });
        let run = move |forced: bool| remove_runner(&name, &RemoveOptions { force: options.force || forced, ..options.clone() }, &account, "");
        batch_task(runner.name(), !forcing, run, |record: RunnerRecord| record.left)
    }).collect();
    let names: Vec<&str> = props.runners.iter().map(LocalRunner::name).collect();
    html! {
        <BatchDialog danger=true heading={tr!("Remove {0}{1}", count_of(names.len(), "runner"), on_computer())} button={t("Remove runners")} {tasks} onclose={props.onclose.clone()}>
            <p>{ names.join(", ") }</p>
            <p>{ tr!("Removes them from {0}: their services and files are deleted. A runner that is running a job is left unchanged unless you cancel its job below.", here()) }</p>
            <Checkbox id="bulk-remove-unregister" label={t("Also remove them from GitHub")} checked={unregister.get()} disabled={offline} onchange={move |on| unregister.set(on)}
                helper={if offline { t("Choose a GitHub account at the top for this, or remove each runner on its own with a token.") } else { t("With the GitHub account chosen at the top. Otherwise GitHub lists them as offline.") }} />
            <Checkbox id="bulk-remove-workspace" label={t("Also delete the work folders setup created")} checked={workspace.get()} onchange={move |on| workspace.set(on)} />
            <Checkbox id="bulk-remove-users" label={t("Also delete the users setup created")} checked={users.get()} onchange={move |on| users.set(on)} helper={t("A user another runner still needs is kept.")} />
            <Checkbox id="bulk-remove-force" label={t("Cancel any running job on these runners and go on if a step fails")} checked={forcing} onchange={move |on| force.set(on)} />
            if is_here() { <p class="helper">{ t("Your computer may ask for administrator authorization for each runner.") }</p> }
        </BatchDialog>
    }
}

#[derive(Properties, PartialEq)]
pub struct RunnerVersionProps {
    pub runner: LocalRunner,
    #[prop_or_default]
    pub rollback: bool,
    /// A version that is already chosen, and reviewed at once.
    #[prop_or_default]
    pub target: AttrValue,
    pub onclose: Callback<bool>,
}

#[component]
pub fn RunnerVersion(props: &RunnerVersionProps) -> Html {
    let runner = &props.runner;
    let name = runner.name().to_owned();
    let (rollback, target, unknown) = (props.rollback, &props.target, runner.job_unknown());
    let version = use_s(|| if target.is_empty() { "latest".into() } else { target.to_string() });
    let plan = use_d::<Option<Vec<ReviewItem>>>();
    let policy = use_s(|| if unknown { String::new() } else { "wait".into() });
    let busy = use_d::<bool>();
    let error = use_d::<String>();
    let refused = use_d::<bool>(); // a job started after the list was read
    let waiting = use_waiting();
    let risky = runner.job_at_risk() || refused.get();
    let review = {
        let name = name.clone();
        move || {
            error.quiet(String::new());
            plan.quiet(None);
            busy.set(true);
            let asked = plan_runner_update(&name, version.get().trim(), rollback);
            go(async move {
                let answer = asked.await;
                busy.quiet(false);
                error.quiet(answer.as_ref().err().cloned().unwrap_or_default());
                plan.set(answer.ok());
            });
        }
    };
    {
        let (review, at_once) = (review.clone(), rollback || !target.is_empty());
        use_effect_with((), move |()| if at_once { review() });
    }
    let apply = {
        let (name, waiting, onclose) = (name.clone(), waiting.clone(), props.onclose.clone());
        move |()| {
            let (waiting, onclose) = (waiting.clone(), onclose.clone());
            let wait = if risky && policy.get() == "wait" { (*waiting.id).clone() } else { String::new() };
            error.quiet(String::new());
            busy.set(true);
            let asked = update_runner(&name, version.get().trim(), rollback, risky && policy.get() == "cancel", &wait);
            go(async move {
                match waiting.follow(asked).await {
                    Ok(_) => onclose.emit(true),
                    Err(failure) => {
                        refused.quiet(refused.get() || needs_force(&failure));
                        busy.quiet(false);
                        error.set(failure);
                    }
                }
            });
        }
    };
    let close = {
        let (waiting, onclose) = (waiting.clone(), props.onclose.clone());
        move |()| {
            let was = waiting.on();
            waiting.stop();
            if was || !busy.get() {
                onclose.emit(false);
            }
        }
    };
    let (saved, installed) = (&runner.record.runner_version, installed_version(runner));
    let current = if installed.is_empty() { "unknown" } else { &installed };
    let updated_itself = if !saved.is_empty() && installed != *saved { tr!(" (it updated itself from {0}, the version saved here)", saved) } else { String::new() };
    let heading = if rollback { tr!("Roll back {0}", name) } else if target.is_empty() { tr!("Change the runner version of {0}", name) } else { tr!("Update {0} to {1}", name, target) };
    let (shown, again, waits) = (plan.get(), review.clone(), waiting.on());
    html! {
        <Dialog heading={heading + &on_computer()} primary={if rollback { t("Roll back") } else if target.is_empty() { t("Switch version") } else { t("Update runner") }} secondary={if waits { t("Stop waiting") } else { t("Cancel") }}
            disabled={busy.get() || shown.is_none() || (risky && policy.get().is_empty())} onclose={close} onsubmit={apply}>
            <div class="stack">
                <p>{ tr!("Current version: {0}{1}. The replaced version stays beside the new one, so you can roll back.", current, updated_itself) }</p>
                if !rollback && target.is_empty() {
                    <div class="toolbar">
                        <TextInput id="runner-version" label={t("Version")} helper={t("latest, an exact version such as 2.338.2, or empty for the version this app pins")} value={version.get()} disabled={busy.get()}
                            onchange={move |value| { plan.quiet(None); version.set(value); }} />
                        <div><Button size="md" kind="tertiary" disabled={busy.get()} onclick={move |_| review()}>{ t("Review") }</Button></div>
                    </div>
                }
                if busy.get() { { loading(if waits { t("Waiting for the job to finish…") } else if shown.is_some() { t("Switching versions…") } else { t("Checking the release on GitHub…") }) } }
                if let Some(plan) = &shown {
                    <dl class="details-list">{ for plan.iter().map(|item| html! {
                        <div key={item.title.clone()} class="details-row"><dt>{ item.title.clone() }</dt><dd>{ item.detail.clone() }if !item.risk.is_empty() { { " · " }<strong class="risk">{ item.risk.clone() }</strong> }</dd></div>
                    }) }</dl>
                }
                if risky {
                    <p>{ if unknown { t("The app couldn’t tell whether a job is running.") } else { t("A job is running.") } }</p>
                    <JobChoice id="runner-version-job" value={policy.get()} onchange={move |value| policy.set(value)} can_wait={!unknown} disabled={busy.get()} cancel={t("Cancel it and switch now")} />
                }
                <ErrorNotice error={error.get()} />
                if !error.get().is_empty() && !target.is_empty() && shown.is_none() { <div><Button size="sm" kind="tertiary" disabled={busy.get()} onclick={move |_| again()}>{ t("Try again") }</Button></div> }
            </div>
        </Dialog>
    }
}

/// A change to one runner's service: its title, its button and what it says once done.
pub struct Verb {
    pub name: &'static str,
    pub title: &'static str,
    pub button: &'static str,
    pub done: &'static str,
    /// Its title when several runners are changed.
    pub several: &'static str,
}

pub const VERBS: [Verb; 7] = [
    Verb { name: "start", title: "Start", button: "Start service", done: "Started", several: "Start" },
    Verb { name: "stop", title: "Stop", button: "Stop service", done: "Stopped", several: "Stop" },
    Verb { name: "restart", title: "Restart", button: "Restart service", done: "Restarted", several: "Restart" },
    Verb { name: "enable", title: "Start at boot", button: "Start at boot", done: "Starts at boot", several: "Start at boot" },
    Verb { name: "disable", title: "Don’t start at boot", button: "Don’t start at boot", done: "Won’t start at boot", several: "Don’t start at boot" },
    Verb { name: "repair", title: "Repair", button: "Repair runner", done: "Repaired", several: "Repair" },
    Verb { name: "clean", title: "Clean the work folder of", button: "Delete job files", done: "Cleaned", several: "Clean work folder" },
];

pub fn verb(name: &str) -> Option<&'static Verb> {
    VERBS.iter().find(|verb| verb.name == name)
}

/// Bulk actions add a move to the runner version this app pins.
pub fn bulk_title(action: &str) -> &'static str {
    verb(action).map_or(t("Update runner"), |verb| t(verb.several))
}

fn interrupts_jobs(action: &str) -> bool {
    ["stop", "restart", "repair", "clean", "update"].contains(&action)
}

#[derive(Properties, PartialEq)]
pub struct ControlRunnerProps {
    pub runner: LocalRunner,
    pub verb: &'static str,
    /// Whether it changed, and what else there is to say.
    pub onclose: Callback<(bool, String)>,
}

/// Every service change shows what it does first; one that can cancel a job needs explicit consent.
#[component]
pub fn ControlRunner(props: &ControlRunnerProps) -> Html {
    let runner = &props.runner;
    let (name, action, unknown) = (runner.name().to_owned(), props.verb, runner.job_unknown());
    let plan = use_d::<Option<Vec<ReviewItem>>>();
    let policy = use_s(|| if unknown { String::new() } else { "wait".into() });
    let waiting = use_waiting();
    let refused = use_d::<bool>(); // a job started after the list was read
    let busy = use_d::<bool>();
    let error = use_d::<String>();
    let risky = interrupts_jobs(action) && (runner.job_at_risk() || refused.get());
    use_live((name.clone(), action), move |(name, action), live| {
        let asked = if *action == "clean" { plan_runner_clean(name) } else { plan_runner_control(name, action) };
        go(async move {
            match asked.await {
                _ if !live.on() => {}
                Ok(items) => plan.set(Some(items)),
                Err(failure) => error.set(failure),
            }
        });
    });
    let apply = {
        let (name, waiting, onclose) = (name.clone(), waiting.clone(), props.onclose.clone());
        move |()| {
            let (name, waiting, onclose) = (name.clone(), waiting.clone(), onclose.clone());
            error.quiet(String::new());
            busy.set(true);
            go(async move {
                let wait = if risky && policy.get() == "wait" { (*waiting.id).clone() } else { String::new() };
                let force = risky && policy.get() == "cancel";
                let nothing = |answer: Answer<Value>| answer.map(|_| String::new());
                let answer = match action {
                    "clean" => waiting.follow(clean_runner(&name, force, &wait)).await,
                    "repair" => nothing(waiting.follow(repair_runner(&name, force, &wait)).await),
                    _ => nothing(waiting.follow(control_runner(&name, action, force, &wait)).await),
                };
                match answer {
                    Ok(detail) => onclose.emit((true, detail)),
                    Err(failure) => {
                        refused.quiet(refused.get() || needs_force(&failure));
                        busy.quiet(false);
                        error.set(failure);
                    }
                }
            });
        }
    };
    let close = {
        let (waiting, onclose) = (waiting.clone(), props.onclose.clone());
        move |()| {
            let was = waiting.on();
            waiting.stop();
            if was || !busy.get() {
                onclose.emit((false, String::new()));
            }
        }
    };
    let Some(verb) = verb(action) else { return anchor() };
    let waits = waiting.on();
    html! {
        <Dialog size="sm" danger={action == "clean" || (risky && policy.get() == "cancel")} heading={format!("{} {name}{}", t(verb.title), on_computer())} label={runner.target().name.clone()} primary={t(verb.button)}
            secondary={if waits { t("Stop waiting") } else { t("Cancel") }} disabled={busy.get() || plan.get().is_none() || (risky && policy.get().is_empty())} onclose={close} onsubmit={apply}>
            <div class="stack">
                if plan.get().is_none() && error.get().is_empty() { { loading(t("Reading what this changes…")) } }
                if let Some(plan) = plan.get() { { plan_list(&plan, t("What this changes")) } }
                if action == "repair" { <p class="helper">{ tr!("Repair reapplies this runner’s saved settings and keeps the GitHub registration. {0}", authorizes()) }</p> }
                if risky {
                    { notice("warning", if unknown { t("The job state is unknown") } else { t("A job is running") }, t("Going ahead now cancels a running job, and GitHub marks it as cancelled.")) }
                    <JobChoice id="control-job" value={policy.get()} onchange={move |value| policy.set(value)} can_wait={!unknown} disabled={busy.get()} cancel={t("Cancel the running job and continue")} />
                }
                if busy.get() { { loading(if waits { t("Waiting for the job to finish…").into() } else if action == "repair" { waiting_text() } else { t("Working…").into() }) } }
                <ErrorNotice error={error.get()} />
            </div>
        </Dialog>
    }
}

#[derive(Properties, PartialEq)]
pub struct BulkRunnersProps {
    pub runners: Vec<LocalRunner>,
    pub action: AttrValue,
    /// The runner version the app there pins.
    pub version: AttrValue,
    pub onclose: Callback<bool>,
}

/// One action on several runners under one authorization; each runner reports its own result.
#[component]
pub fn BulkRunners(props: &BulkRunnersProps) -> Html {
    let policy = use_s(|| "leave".to_owned());
    let waiting = use_waiting();
    let busy = use_d::<bool>();
    let error = use_d::<String>();
    let results = use_d::<Option<Vec<(String, HelperResult)>>>();
    let (action, version) = (props.action.clone(), props.version.clone());
    // An update never takes a runner back to an older version; only its own dialog can do that.
    let is_ahead = |runner: &&LocalRunner| action == "update" && !version.is_empty() && newer(&installed_version(runner), &version);
    let (ahead, runners): (Vec<&LocalRunner>, Vec<&LocalRunner>) = props.runners.iter().partition(is_ahead);
    let named = |runners: &[&LocalRunner]| runners.iter().map(|runner| runner.name().to_owned()).collect::<Vec<_>>();
    let names = named(&runners);
    let count = count_of(names.len(), "runner");
    let interrupts = interrupts_jobs(&action);
    let at_risk = named(&runners.iter().filter(|runner| interrupts && runner.job_at_risk()).copied().collect::<Vec<_>>());
    // Consent covers the jobs shown when it was given; a job that starts later needs it again.
    use_effect_with(at_risk.clone(), move |_| {
        if policy.get() == "cancel" {
            policy.set("leave".into());
        }
    });
    let apply = {
        let (action, names, waiting) = (action.clone(), names.clone(), waiting.clone());
        move || {
            let (names, waiting) = (names.clone(), waiting.clone());
            let wait = if policy.get() == "wait" { (*waiting.id).clone() } else { String::new() };
            error.quiet(String::new());
            busy.set(true);
            let asked = bulk_runners(&action, &names, policy.get() == "cancel", &wait);
            go(async move {
                let answer = waiting.follow(asked).await;
                busy.quiet(false);
                match answer {
                    Ok(mut reply) => {
                        reply.resize(names.len(), HelperResult { error: t("No result was reported").into(), ..HelperResult::default() });
                        results.set(Some(names.into_iter().zip(reply).collect()));
                    }
                    Err(failure) => error.set(failure + if wait.is_empty() { "" } else { t(" Runners changed before that stay changed; the list shows them.") }),
                }
            });
        }
    };
    let close = {
        let (waiting, onclose) = (waiting.clone(), props.onclose.clone());
        move || {
            if waiting.on() {
                waiting.stop();
            } else if !busy.get() {
                onclose.emit(results.get().is_some() || !error.get().is_empty());
            }
        }
    };
    let (shown, waits, closing) = (results.get(), waiting.on(), close.clone());
    let finished = shown.is_some();
    html! {
        <Dialog size="sm" danger={policy.get() == "cancel" && !finished} heading={format!("{}: {count}{}", bulk_title(&action), on_computer())} primary={if finished { t("Done").into() } else { tr!("Apply to {0}", count) }}
            secondary={if finished { "" } else if waits { t("Stop waiting") } else { t("Cancel") }} disabled={busy.get() || names.is_empty()} onclose={move |()| closing()} onsubmit={move |()| if finished { close() } else { apply() }}>
            <div class="stack">
                if let Some(results) = shown {
                    <div role="status" aria-label={t("Results")}><dl class="details-list">
                        { for results.iter().enumerate().map(|(index, (name, result))| result_row(index, name, &result.error, if result.text.is_empty() { t("Done").into() } else { tr!("Done · {0}", result.text).into() })) }
                    </dl></div>
                } else {
                    <p>{ names.join(", ") }</p>
                    if action == "update" { <p>{ tr!("Installs runner version {0}. The replaced version is kept for rollback.", if version.is_empty() { t("pinned by this app") } else { &version }) }</p> }
                    if action == "clean" { <p>{ t("Deletes checkouts, downloaded actions and temporary files that jobs left. Tool caches, registrations and settings stay.") }</p> }
                    if !ahead.is_empty() { <p>{ tr!("Left unchanged, because they have a newer version: {0}.", named(&ahead).join(", ")) }</p> }
                    <p class="helper">{ tr!("{0} Each runner is changed and recorded on its own, and one failure doesn’t stop the others.", authorizes()) }</p>
                    if !at_risk.is_empty() { { notice("warning", t("Jobs may be running"), tr!("{0}: running a job, or the job state is unknown. These are left unchanged unless you choose otherwise.", at_risk.join(", "))) } }
                    if interrupts {
                        <JobChoice id="bulk-job" value={policy.get()} onchange={move |value| policy.set(value)} disabled={busy.get()} leave={t("Leave runners with a job unchanged")} cancel={t("Cancel any running job on these runners and continue")} />
                    }
                }
                if busy.get() { { loading(if waits { t("Changing them one after the other, and waiting for jobs to finish…").into() } else { waiting_text() }) } }
                <ErrorNotice error={error.get()} />
            </div>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_change_without_the_built_in_ones() {
        let label = |name: &str, kind: &str| Label { name: name.into(), r#type: kind.into(), ..Label::default() };
        let labels = [label("self-hosted", "read-only"), label("GPU", "custom"), label("fast", "custom")];
        let list = |text: &str| label_list(text);
        assert_eq!(changed_labels(&labels, &list("new, fast, new"), &list("gpu, self-hosted")), ["fast", "new"]);
    }
}
