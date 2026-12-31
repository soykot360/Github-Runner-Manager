//! Pieces every view uses: errors, long values, steps of an operation, and what refreshes a section.

use std::future::Future;

use gloo::events::EventListener;
use serde::Deserialize;
use wasm_bindgen::JsCast;
use web_sys::Element;
use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::api::*;
use crate::calls::choose_folder;
use crate::carbon::*;
use crate::overlay::*;
use crate::state::*;

#[derive(Properties, PartialEq)]
pub struct ErrorNoticeProps {
    pub error: AttrValue,
    #[prop_or("Operation failed".into())]
    pub title: AttrValue,
}

#[component]
pub fn ErrorNotice(props: &ErrorNoticeProps) -> Html {
    let node = use_node_ref();
    {
        // A long dialog would otherwise show it below what fits, with nothing that says so.
        let node = node.clone();
        use_effect_with(props.error.clone(), move |_| {
            if let Some(element) = node.cast::<Element>().filter(|element| matches!(element.closest("[role=dialog]"), Ok(Some(_)))) {
                let options = web_sys::ScrollIntoViewOptions::new();
                options.set_block(web_sys::ScrollLogicalPosition::Nearest);
                element.scroll_into_view_with_scroll_into_view_options(&options);
            }
        });
    }
    if props.error.is_empty() {
        return anchor();
    }
    html! { <div ref={node}>{ notice("error", props.title.clone(), props.error.clone()) }</div> }
}

#[derive(Properties, PartialEq)]
pub struct LongTextProps {
    #[prop_or_default]
    pub class: &'static str,
    pub children: Html,
}

/// Shows two lines of a long value, and the rest on request, so one cell can't stretch its row.
#[component]
pub fn LongText(props: &LongTextProps) -> Html {
    let node = use_node_ref();
    let open = use_d::<bool>();
    let cut = use_d::<bool>();
    {
        let node = node.clone();
        use_effect_with((open.get(), props.children.clone()), move |(open, _)| {
            let watch = node.cast::<Element>().filter(|_| !open).map(|element| {
                let seen = element.clone();
                let measure = move || {
                    let now = seen.scroll_height() > seen.client_height() + 1;
                    if now != cut.get() {
                        cut.set(now);
                    }
                };
                measure();
                on_resize(&element, measure)
            });
            move || drop(watch)
        });
    }
    html! {
        <span class={classes!("long-text", props.class)}>
            <span ref={node} class={(!open.get()).then_some("long-text__cut")}>{ props.children.clone() }</span>
            if cut.get() || open.get() {
                <button type="button" class="link-button long-text__more" aria-expanded={open.get().to_string()} onclick={move |_| open.set(!open.get())}>{ if open.get() { t("Show less") } else { t("Show all") } }</button>
            }
        </span>
    }
}

#[derive(Properties, PartialEq)]
pub struct EmptyStateProps {
    pub title: AttrValue,
    #[prop_or_default]
    pub children: Html,
}

#[component]
pub fn EmptyState(props: &EmptyStateProps) -> Html {
    let id = use_id("empty");
    html! { <section class="empty-state" aria-labelledby={(*id).clone()}><h2 id={(*id).clone()} class="empty">{ props.title.clone() }</h2>{ props.children.clone() }</section> }
}

fn step_title(name: &str) -> &str {
    match name {
        "user" => t("Operating-system user"),
        "directories" => t("Runner and work folders"),
        "package" => t("Verified runner package"),
        "dependencies" => t("Runner libraries"),
        "folders" => t("Extra folder access"),
        "docker" => t("Docker access"),
        "register" => t("GitHub registration"),
        "service" => t("Service"),
        "verify" => t("Checks as the runner user"),
        "isolation" | "remove: isolation" => t("Login and network limits"),
        "rename" => t("Rename"),
        "wait" => t("Running job"),
        "clean" | "remove: workspace" => t("Work folder"),
        "remove: stop service" => t("Stop and uninstall the service"),
        "remove: unregister" => t("Remove from GitHub"),
        "remove: docker access" => t("Revoke Docker access"),
        "remove: folder access" => t("Revoke folder access"),
        "remove: runner files" => t("Delete runner files"),
        "remove: user" => t("Runner user"),
        name => name,
    }
}

fn step_tag(status: &str) -> Html {
    let (color, text) = match status {
        "pending" => ("gray", t("Waiting")),
        "running" => ("blue", t("In progress")),
        "done" => ("green", t("Done")),
        "failed" => ("red", t("Failed")),
        "cancelled" => ("magenta", t("Stopped")),
        "skipped" => ("cool-gray", t("Skipped")),
        other => ("gray", other),
    };
    tag(color, text.to_owned())
}

pub fn step_list(steps: &[SetupStep], label: impl Into<AttrValue>) -> Html {
    html! {
        <ol class="step-list" aria-label={label.into()} aria-live="polite">
            { for steps.iter().map(|step| html! {
                <li key={step.name.clone()}>
                    { step_tag(&step.status) }
                    <span><strong>{ step_title(&step.name).to_owned() }</strong>if !step.detail.is_empty() { <span class="step-detail">{ step.detail.clone() }</span> }</span>
                </li>
            }) }
        </ol>
    }
}

/// Listens to what the shell tells the page, until the answer is dropped. The shell dispatches it as an event on the
/// window whose detail is JSON.
pub fn on_event<T: for<'de> Deserialize<'de>>(name: &'static str, work: impl Fn(T) + 'static) -> EventListener {
    EventListener::new(&window(), name, move |event| {
        let detail = event.unchecked_ref::<web_sys::CustomEvent>().detail().as_string().unwrap_or_default();
        if let Ok(detail) = serde_json::from_str(&detail) {
            work(detail);
        }
    })
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Progress {
    pub runner: String,
    pub step: SetupStep,
}

/// Follows the steps of one runner while an operation runs.
#[hook]
pub fn use_progress(runner: &str) -> S<Vec<SetupStep>> {
    let steps = use_d::<Vec<SetupStep>>();
    use_effect_with(runner.to_owned(), move |runner| {
        let runner = runner.clone();
        let listener = on_event("runner:progress", move |progress: Progress| {
            if progress.runner != runner {
                return;
            }
            steps.change(|steps| match steps.iter_mut().find(|step| step.name == progress.step.name) {
                Some(step) => *step = progress.step,
                None => steps.push(progress.step),
            });
        });
        move || drop(listener)
    });
    steps
}

#[derive(Properties, PartialEq)]
pub struct FolderInputProps {
    pub id: AttrValue,
    pub label: AttrValue,
    pub value: AttrValue,
    pub onchange: Callback<String>,
    #[prop_or_default]
    pub placeholder: AttrValue,
    #[prop_or_default]
    pub helper: AttrValue,
}

/// A folder, typed or picked. Folders of another computer can only be typed.
#[component]
pub fn FolderInput(props: &FolderInputProps) -> Html {
    let failure = use_d::<String>();
    let typed = {
        let onchange = props.onchange.clone();
        move |text: String| {
            failure.quiet(String::new());
            onchange.emit(text);
        }
    };
    let pick = {
        let onchange = props.onchange.clone();
        move |_| {
            let onchange = onchange.clone();
            go(async move {
                match choose_folder().await {
                    Ok(path) if path.is_empty() => {}
                    Ok(path) => {
                        failure.quiet(String::new());
                        onchange.emit(path);
                    }
                    Err(error) => failure.set(error),
                }
            });
        }
    };
    html! {
        <div class="folder-input">
            <TextInput id={props.id.clone()} label={props.label.clone()} value={props.value.clone()} placeholder={props.placeholder.clone()} helper={props.helper.clone()} invalid={failure.get()} onchange={typed} />
            if is_here() { <Button size="md" kind="tertiary" onclick={pick}>{ t("Browse…") }</Button> }
        </div>
    }
}

/// Orders as people read: without case, and whole numbers by their value.
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    fn parts(text: &str) -> Vec<(u64, String)> {
        let mut parts: Vec<(u64, String)> = Vec::new();
        for c in text.to_lowercase().chars() {
            let digit = c.is_ascii_digit();
            match parts.last_mut() {
                Some((_, part)) if part.starts_with(|first: char| first.is_ascii_digit()) == digit => part.push(c),
                _ => parts.push((0, c.into())),
            }
        }
        for (number, part) in &mut parts {
            // Text sorts after every number.
            *number = part.parse().unwrap_or(u64::MAX);
        }
        parts
    }
    parts(a).cmp(&parts(b))
}

/// Refreshes the section on screen after every change, and again while services and GitHub catch up with it.
#[hook]
pub fn use_after_change(refresh: Callback<()>) {
    let latest = use_latest(Some(refresh));
    let timers = use_mut_ref(Vec::new);
    use_effect_with((), move |()| {
        let kept = timers.clone();
        let watch = watch(Told::Finished, move || {
            let again = move || {
                if let Some(refresh) = latest.get() {
                    refresh.emit(());
                }
            };
            *kept.borrow_mut() = [0, 3, 10, 25].map(|seconds| after(seconds * 1000, again)).into();
        });
        move || {
            drop(watch);
            timers.borrow_mut().clear();
        }
    });
}

/// One operation at a time per panel, with its error.
#[derive(Clone, Copy, PartialEq)]
pub struct Operation {
    pub busy: S<String>,
    pub error: S<String>,
}

#[hook]
pub fn use_operation() -> Operation {
    Operation { busy: use_d(), error: use_d() }
}

impl Operation {
    pub fn is_busy(self) -> bool {
        !self.busy.get().is_empty()
    }

    /// Runs unless something already runs here.
    pub fn run(self, label: impl Into<String>, work: impl Future<Output = Answer<()>> + 'static) {
        if self.is_busy() {
            return;
        }
        self.error.quiet(String::new());
        self.busy.set(label.into());
        go(async move {
            let answer = work.await;
            self.busy.quiet(String::new());
            self.error.set(answer.err().unwrap_or_default());
        });
    }

    pub fn status(self) -> Html {
        let busy = self.busy.get();
        html! { <>if !busy.is_empty() { { loading(busy) } }<ErrorNotice error={self.error.get()} /></> }
    }
}

/// The ids of a list of checked rows, with one put in or taken out.
pub fn toggled(list: &[String], name: &str, on: bool) -> Vec<String> {
    let rest = list.iter().filter(|other| *other != name).cloned();
    if on { rest.chain([name.to_owned()]).collect() } else { rest.collect() }
}

pub fn gib(bytes: f64) -> String {
    tr!("{0} GiB", format!("{:.1}", bytes / 1024f64.powi(3)))
}

/// One titled part of an overview.
pub fn part(title: &'static str, content: Html) -> Html {
    html! { <section class="overview-part" aria-label={title}><h2 class="section-heading">{ title }</h2><dl class="details-list">{ content }</dl></section> }
}

/// What a change does, before it runs.
pub fn plan_list(items: &[ReviewItem], label: impl Into<AttrValue>) -> Html {
    html! {
        <dl class="details-list" aria-label={some(label)}>
            { for items.iter().map(|item| html! {
                <div key={item.title.clone()} class="details-row">
                    <dt>{ item.title.clone() }</dt>
                    <dd>{ item.detail.clone() }if !item.risk.is_empty() { <strong class="risk">{ format!(" {}", item.risk) }</strong> }</dd>
                </div>
            }) }
        </dl>
    }
}

/// A date as milliseconds; not a number when it can't be read.
pub fn milliseconds(date: &str) -> f64 {
    js_sys::Date::parse(date)
}
fn local(date: &str) -> js_sys::Date {
    js_sys::Date::new(&date.into())
}
pub fn date_time(date: &str) -> String {
    local(date).to_locale_string("default", &js_sys::Object::new()).into()
}
pub fn date(date: &str) -> String {
    local(date).to_locale_date_string("default", &js_sys::Object::new()).into()
}
pub fn time(date: &str) -> String {
    local(date).to_locale_time_string("default").into()
}
