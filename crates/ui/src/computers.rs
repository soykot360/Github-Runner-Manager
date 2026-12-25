//! The computers whose runners are managed from here: this one and others over SSH.

use std::collections::BTreeMap;

use futures_util::future::{join, join_all};
use web_sys::Storage;
use yew::prelude::*;

use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::overlay::*;
use crate::runners::{outdated, summary};
use crate::shared::*;
use crate::state::*;

pub type Names = BTreeMap<String, String>;

pub fn storage() -> Option<Storage> {
    window().local_storage().ok()?
}

fn stored<T: Default>(key: &str, read: impl FnOnce(&str) -> Option<T>) -> T {
    storage().and_then(|storage| storage.get_item(key).ok()?).and_then(|text| read(&text)).unwrap_or_default()
}

fn store(key: &str, value: &impl serde::Serialize) {
    // Without storage, what is set stays for this session.
    if let (Some(storage), Ok(text)) = (storage(), serde_json::to_string(value)) {
        let _ = storage.set_item(key, &text);
    }
}

const COMPUTERS: &str = "grm.computers";
const NAMES: &str = "grm.computer-names";

/// SSH addresses only: keys, passwords and host settings stay with ssh itself.
pub fn stored_computers() -> Vec<String> {
    stored(COMPUTERS, |text| Some(serde_json::from_str::<Vec<serde_json::Value>>(text).ok()?.iter().filter_map(|item| Some(item.as_str()?.into())).collect()))
}
pub fn store_computers(computers: &[String]) {
    store(COMPUTERS, &computers);
}
pub fn stored_names() -> Names {
    let text = |(address, name): (&String, &serde_json::Value)| Some((address.clone(), name.as_str().filter(|name| !name.is_empty())?.to_owned()));
    stored(NAMES, |json| Some(serde_json::from_str::<serde_json::Value>(json).ok()?.as_object()?.iter().filter_map(text).collect()))
}
pub fn store_names(names: &Names) {
    store(NAMES, names);
}

pub fn name_of(names: S<Names>, address: &str) -> String {
    names.get().remove(address).unwrap_or_else(|| address.into())
}

/// What the application says about a computer without the app, or with one that can't answer.
const NOT_INSTALLED: &str = "does not have GitHub Runner Manager";
const TOO_OLD: &str = "is too old to be managed from here";

/// What the list shows about a computer; each part arrives on its own.
#[derive(Clone, Default, PartialEq)]
struct Info {
    loading: bool,
    version: String,
    problem: String,
    update: Option<UpdateResult>,
    update_problem: String,
    runners: Option<Vec<LocalRunner>>,
    runner_version: String,
    runners_problem: String,
}

impl Info {
    fn outdated(&self) -> Vec<&LocalRunner> {
        outdated(self.runners.as_deref().unwrap_or_default(), &self.runner_version)
    }
}

/// One line of the update dialog: the app of a computer, or its outdated runners.
#[derive(Clone, PartialEq)]
struct Task {
    address: String,
    text: String,
    what: What,
}

#[derive(Clone, PartialEq)]
enum What {
    /// Without a found update, the version used here.
    App(Option<Box<UpdateResult>>),
    Runners(Vec<String>),
}

impl Task {
    fn key(&self) -> String {
        format!("{} {}", if matches!(self.what, What::App(_)) { "app" } else { "runners" }, self.address)
    }
}

#[derive(Clone, Default, PartialEq)]
struct Line {
    name: String,
    done: String,
    error: String,
}

#[derive(Clone, Default, PartialEq)]
struct Missing {
    address: String,
    label: String,
    add: bool,
    /// cli, desktop or installed.
    product: String,
}

#[derive(Clone, Default, PartialEq)]
struct Updating {
    targets: Vec<String>,
    skipped: Vec<String>,
    /// The busy runners the user agreed to interrupt.
    forced: Option<String>,
}

pub fn plural(count: usize) -> String {
    format!("{count} {}", if count == 1 { "runner" } else { "runners" })
}

pub fn focus_heading() {
    focus_first(&["main h1"]);
}

#[derive(Properties, PartialEq)]
pub struct ComputersProps {
    pub visible: bool,
    pub computers: S<Vec<String>>,
    pub names: S<Names>,
    /// What the two hold now, so that a change shows the page again.
    pub list: Vec<String>,
    pub shown_names: Names,
    pub current: AttrValue,
    pub changing: bool,
    pub account: AttrValue,
    /// An address and its new name; an empty one goes back to the address.
    pub onrename: Callback<(String, String)>,
    pub onchoose: Callback<String>,
    pub onupdates: Callback<()>,
    pub onrunners: Callback<String>,
}

/// The state behind the page, which its operations share.
#[derive(Clone, Copy)]
struct Page {
    computers: S<Vec<String>>,
    names: S<Names>,
    op: Operation,
    notice: S<String>,
    results: S<Vec<Line>>,
    infos: S<BTreeMap<String, Info>>,
    /// The newest read of each computer; older answers are dropped.
    reads: S<BTreeMap<String, usize>>,
    /// A read after a long update uses the account chosen by then.
    read_as: S<String>,
    address: S<String>,
    name: S<String>,
    /// The Add dialog; it stays open until the computer answers.
    adding: S<bool>,
    missing: S<Option<Missing>>,
    rename: S<Option<Callback<(String, String)>>>,
}

impl Page {
    fn name_of(self, address: &str) -> String {
        name_of(self.names, address)
    }
    fn shown(self, address: &str) -> String {
        if address.is_empty() { "This computer".into() } else { self.name_of(address) }
    }
    fn all(self) -> Vec<String> {
        [String::new()].into_iter().chain(self.computers.get()).collect()
    }

    fn read(self, target: &str) {
        let target = target.to_owned();
        let id = self.reads.get().get(&target).copied().unwrap_or_default() + 1;
        let mut reads = self.reads.get();
        reads.insert(target.clone(), id);
        self.reads.quiet(reads);
        let of = target.clone();
        let put = move |change: &dyn Fn(&mut Info)| {
            if self.reads.get().get(&of) == Some(&id) {
                self.infos.change(|infos| change(infos.entry(of.clone()).or_insert_with(|| Info { loading: true, ..Info::default() })));
            }
        };
        put(&|info| info.loading = true);
        go(async move {
            match version_of(&target).await {
                Err(failure) => put(&|info| *info = Info { problem: failure.clone(), ..Info::default() }),
                Ok(version) => {
                    put(&|info| {
                        info.version = version.clone();
                        info.problem = String::new();
                    });
                    let update = async {
                        let found = check_update_of(&target).await;
                        put(&|info| {
                            info.update = found.as_ref().ok().cloned();
                            info.update_problem = found.as_ref().err().cloned().unwrap_or_default();
                        });
                    };
                    let runners = async {
                        let account = self.read_as.get();
                        let (runners, defaults) = join(runners_of(&target, &account).into_future(), runner_defaults_of(&target).into_future()).await;
                        let read = runners.and_then(|runners| Ok((runners, defaults?)));
                        put(&|info| match &read {
                            Ok((runners, defaults)) => {
                                info.runners = Some(runners.clone());
                                info.runner_version = defaults.runner_version.clone();
                                info.runners_problem = String::new();
                            }
                            Err(failure) => {
                                info.runners = None;
                                info.runners_problem = failure.clone();
                            }
                        });
                    };
                    join(update, runners).await;
                }
            }
            put(&|info| info.loading = false);
        });
    }

    /// An updated runner needs a few seconds to connect to GitHub again.
    fn read_after_change(self, target: &str) {
        self.read(target);
        let target = target.to_owned();
        after(10_000, move || {
            if self.reads.get().contains_key(&target) {
                self.read(&target);
            }
        })
        .forget();
    }

    fn forget(self, target: &str) {
        let mut reads = self.reads.get();
        reads.remove(target);
        self.reads.quiet(reads);
        self.infos.change(|infos| drop(infos.remove(target)));
    }

    fn info(self, target: &str) -> Option<Info> {
        self.infos.get().remove(target)
    }

    /// This computer's own app restarts to update, so that stays under Application updates.
    fn tasks_for(self, target: &str) -> Vec<Task> {
        let info = self.info(target).unwrap_or_default();
        let shown = self.shown(target);
        let task = |text, what| Task { address: target.into(), text, what };
        let mut tasks = Vec::new();
        if !target.is_empty() {
            if info.problem.contains(TOO_OLD) {
                tasks.push(task(format!("{shown}: app, too old → the version used here"), What::App(None)));
            } else if let Some(update) = info.update.as_ref().filter(|update| update.status == "available" && update.artifact.is_some()) {
                tasks.push(task(format!("{shown}: app {} → {}", update.current, update.version), What::App(Some(Box::new(update.clone())))));
            }
        }
        let names: Vec<String> = info.outdated().iter().map(|runner| runner.name().to_owned()).collect();
        if !names.is_empty() {
            tasks.push(task(format!("{shown}: {} → {} ({})", plural(names.len()), info.runner_version, names.join(", ")), What::Runners(names)));
        }
        tasks
    }

    /// Whether another computer reads the same: confirmations tell computers apart by name.
    fn taken(self, name: &str, except: Option<&str>) -> bool {
        let name = name.to_lowercase();
        self.all().iter().filter(|item| Some(item.as_str()) != except).any(|item| {
            let own = if item.is_empty() { "this computer".into() } else { item.to_lowercase() };
            own == name || self.name_of(item).to_lowercase() == name
        })
    }

    fn run(self, label: String, work: impl Future<Output = Answer<()>> + 'static) {
        if self.op.is_busy() {
            return;
        }
        self.notice.quiet(String::new());
        self.results.quiet(Vec::new());
        self.op.run(label, work);
    }

    fn add(self, target: &str, label: &str) {
        self.computers.change(|list| {
            if !list.iter().any(|item| item == target) {
                list.push(target.into());
            }
        });
        if let Some(rename) = self.rename.get().filter(|_| !label.is_empty()) {
            rename.emit((target.into(), label.into()));
        }
        self.address.quiet(String::new());
        self.name.quiet(String::new());
        self.adding.set(false);
    }

    /// Offers to put the app right from here when that is what the failure is about.
    fn offer_install(self, failure: String, target: String, add: bool, label: String) -> Answer<()> {
        let old = failure.contains(TOO_OLD);
        if !old && !failure.contains(NOT_INSTALLED) {
            return Err(failure);
        }
        self.adding.quiet(false);
        self.missing.set(Some(Missing { address: target, label, add, product: if old { "installed" } else { "cli" }.into() }));
        Ok(())
    }

    fn install_missing(self) {
        let Some(Missing { address, label, add, product }) = self.missing.get() else { return };
        self.missing.set(None);
        let installed = product == "installed";
        self.run(format!("{} GitHub Runner Manager on {}. This can take a few minutes…", if installed { "Updating" } else { "Installing" }, self.name_of(&address)), async move {
            let version = install_on_computer(&address, &product).await?;
            if add { self.add(&address, &label) } else { self.read_after_change(&address) }
            let shown = if label.is_empty() { self.name_of(&address) } else { label };
            let what = if installed { "Updated GitHub Runner Manager to" } else { "Installed GitHub Runner Manager" };
            self.notice.set(format!("{what} {version} on {shown}{}.", if add { " and added it" } else { "" }));
            Ok(())
        });
    }

    fn check(self, target: String, add: bool, label: String) {
        self.run(format!("Connecting to {}…", self.name_of(&target)), async move {
            let version = match version_of(&target).await {
                Ok(version) => version,
                Err(failure) => return self.offer_install(failure, target, add, label),
            };
            if add { self.add(&target, &label) } else { self.read(&target) }
            let shown = if label.is_empty() { self.name_of(&target) } else { label };
            self.notice.set(format!("{} {shown}. It runs GitHub Runner Manager {version}.", if add { "Added" } else { "Connected to" }));
            Ok(())
        });
    }

    async fn perform(self, task: Task, force: bool) -> Vec<Line> {
        let shown = self.shown(&task.address);
        let kind = if matches!(task.what, What::App(_)) { "app" } else { "runners" };
        let work = async {
            let names = match &task.what {
                What::App(found) => {
                    let version = match found {
                        Some(found) => install_update_of(&task.address, found).await.map(|_| found.version.clone())?,
                        None => install_on_computer(&task.address, "installed").await?,
                    };
                    return Ok(vec![Line { name: shown.clone(), done: format!("App updated to {version}"), error: String::new() }]);
                }
                What::Runners(names) => names,
            };
            // Read again, so a runner that got a newer version meanwhile is not put back.
            let (runners, defaults) = join(runners_of(&task.address, &self.read_as.get()).into_future(), runner_defaults_of(&task.address).into_future()).await;
            let (runners, defaults) = (runners?, defaults?);
            let old: Vec<String> = outdated(&runners, &defaults.runner_version).iter().map(|runner| runner.name().to_owned()).filter(|name| names.contains(name)).collect();
            let old: Vec<String> = names.iter().filter(|name| old.contains(name)).cloned().collect();
            let reply = if old.is_empty() { Vec::new() } else { update_runners_of(&task.address, &old, force).await? };
            Ok(names.iter().map(|name| {
                let at = old.iter().position(|other| other == name);
                Line {
                    name: format!("{shown} · {name}"),
                    done: if at.is_some() { "Runner updated" } else { "Nothing to update" }.into(),
                    error: at.map_or_else(String::new, |at| reply.get(at).map_or_else(|| "No result was reported".into(), |result| result.error.clone())),
                }
            }).collect())
        };
        let answer: Answer<Vec<Line>> = work.await;
        answer.unwrap_or_else(|error| vec![Line { name: format!("{} · {kind}", self.shown(&task.address)), done: String::new(), error }])
    }

    /// Computers side by side; on each one the app first, because it brings the runner version.
    fn apply_updates(self, tasks: Vec<Task>, force: bool) {
        let mut targets: Vec<String> = tasks.iter().map(|task| task.address.clone()).collect();
        targets.dedup();
        self.run("Updating. This can take a few minutes…".into(), async move {
            let done = join_all(targets.into_iter().map(|target| {
                let tasks: Vec<Task> = tasks.iter().filter(|task| task.address == target).cloned().collect();
                async move {
                    let mut lines = Vec::new();
                    for task in tasks {
                        lines.extend(self.perform(task, force).await);
                    }
                    self.read_after_change(&target);
                    lines
                }
            }));
            self.results.set(done.await.concat());
            Ok(())
        });
    }
}

/// Stays mounted while hidden, so an update of another computer keeps its result.
#[component]
pub fn Computers(props: &ComputersProps) -> Html {
    let page = Page {
        computers: props.computers,
        names: props.names,
        op: use_operation(),
        notice: use_d(),
        results: use_d(),
        infos: use_d(),
        reads: use_d(),
        read_as: use_d(),
        address: use_d(),
        name: use_d(),
        adding: use_d(),
        missing: use_d(),
        rename: use_latest(Some(props.onrename.clone())),
    };
    let update = use_d::<Option<(String, UpdateResult)>>();
    let renaming = use_d::<Option<(String, String)>>();
    let found = use_d::<Option<(Vec<String>, Vec<String>)>>(); // all of them, and the chosen ones
    let updating = use_d::<Option<Updating>>();
    let shown_before = use_d::<bool>();
    // Read whenever the page is shown, because runners change on other pages, and when a computer is added. The account
    // tells which version a runner that updated itself has.
    use_effect_with((props.visible, props.computers.get(), props.account.clone()), move |(visible, _, account)| {
        let again = !shown_before.get() || page.read_as.get() != **account;
        shown_before.quiet(*visible);
        if !visible {
            return;
        }
        page.read_as.quiet(account.to_string());
        for target in page.all() {
            if again || !page.reads.get().contains_key(&target) {
                page.read(&target);
            }
        }
    });

    let busy = page.op.is_busy();
    let label = page.op.busy.get();
    let error = page.op.error.get();
    let adding = page.adding.get();
    // The dialog follows what the computers answer now, so a runner that started a job since shows there.
    let open_tasks = move |targets: Vec<String>| {
        updating.set(Some(Updating { targets: targets.clone(), ..Updating::default() }));
        targets.iter().for_each(|target| page.read(target));
    };
    // Only names are read, and nothing connects to a computer that isn't added.
    let find_computers = move |_| {
        page.run("Reading your SSH configuration…".into(), async move {
            let all: Vec<String> = ssh_computers().await?.into_iter().filter(|item| !page.taken(item, None)).collect();
            if all.is_empty() {
                page.notice.set("Your SSH configuration (~/.ssh/config) names no other computers to add.".into());
            } else {
                found.set(Some((all, Vec::new())));
            }
            Ok(())
        });
    };
    let find_update = move |target: String| {
        page.run(format!("Checking for an app update on {}…", page.name_of(&target)), async move {
            let answer = match check_update_of(&target).await {
                Ok(answer) => answer,
                Err(failure) => return page.offer_install(failure, target, false, String::new()),
            };
            if answer.status == "available" && answer.artifact.is_some() {
                update.set(Some((target, answer)));
            } else if answer.status == "up_to_date" {
                page.notice.set(format!("{} has the newest version, {}.", page.name_of(&target), answer.current));
            } else {
                page.notice.set(format!("No update for {}: there is no package for its system.", page.name_of(&target)));
            }
            Ok(())
        });
    };

    let row = |item: String| {
        let info = page.info(&item);
        let shown = page.shown(&item);
        let is_current = props.current == item;
        let tasks = page.tasks_for(&item);
        let runners = match &info {
            Some(info) if info.runners.is_some() => {
                let runners = info.runners.as_deref().unwrap_or_default();
                let old = info.outdated().len();
                let (item, onrunners) = (item.clone(), props.onrunners.clone());
                html! {
                    <>
                        <button type="button" class="link-button" aria-label={format!("{} on {shown}", plural(runners.len()))} disabled={!is_current && props.changing}
                            onclick={move |_| { onrunners.emit(item.clone()); focus_heading(); }}>{ plural(runners.len()) }</button>
                        <LongText class="cell-detail">{ summary(runners) }</LongText>
                        if old > 0 { <span class="cell-detail cell-detail--warning">{ format!("{old} can update to {}", info.runner_version) }</span> }
                    </>
                }
            }
            Some(info) if !info.runners_problem.is_empty() => html! { <LongText class="cell-detail">{ format!("Couldn’t read them: {}", info.runners_problem) }</LongText> },
            Some(info) if info.loading && info.problem.is_empty() => html! { <span class="cell-detail">{ "Reading…" }</span> },
            _ => html! { "–" },
        };
        let absent = info.as_ref().is_some_and(|info| info.problem.contains(NOT_INSTALLED));
        let menu = {
            let of = || item.clone();
            let (to_rename, to_check, to_update, to_remove) = (of(), of(), of(), of());
            let (onchoose, shown) = (props.onchoose.clone(), shown.clone());
            vec![
                // Disabled while adding, so a new name can't become a duplicate.
                crate::overlay::item("Rename…", move || renaming.set(Some((to_rename.clone(), page.name_of(&to_rename))))).off(busy),
                crate::overlay::item("Check connection", move || page.check(to_check.clone(), false, String::new())),
                crate::overlay::item("Update app…", move || find_update(to_update.clone())),
                Entry::Divider,
                crate::overlay::item("Remove from list", move || {
                    if let Some(rename) = page.rename.get() {
                        rename.emit((to_remove.clone(), String::new()));
                    }
                    if is_current {
                        onchoose.emit(String::new());
                    }
                    page.computers.change(|list| list.retain(|other| *other != to_remove));
                    page.forget(&to_remove);
                    focus_heading();
                    page.op.error.set(String::new());
                    page.notice.set(format!("Removed {shown} from the list. Nothing changed on it."));
                }).off(is_current && props.changing).danger(),
            ]
        };
        let (to_update, to_install, to_use, onchoose) = (item.clone(), item.clone(), item.clone(), props.onchoose.clone());
        html! {
            <tr key={item.clone()}>
                <td>{ format!("{shown} ") }if is_current { { tag("blue", "Current") } }if shown != item && !item.is_empty() { <span class="cell-detail">{ item.clone() }</span> }</td>
                <td>{ app_version(info.as_ref(), item.is_empty().then(|| props.onupdates.clone())) }</td>
                <td class="runners-cell">{ runners }</td>
                <td class="actions-cell"><div class="toolbar" role="group" aria-label={format!("Actions for {shown}")}>
                    if !tasks.is_empty() { <Button size="sm" kind="tertiary" disabled={busy} onclick={move |_| open_tasks(vec![to_update.clone()])}>{ "Update…" }</Button> }
                    if absent { <Button size="sm" kind="tertiary" disabled={busy} onclick={move |_| page.missing.set(Some(Missing { address: to_install.clone(), product: "cli".into(), ..Missing::default() }))}>{ "Install…" }</Button> }
                    <Button size="sm" kind="ghost" disabled={is_current || props.changing} onclick={move |_| { onchoose.emit(to_use.clone()); focus_heading(); }}>{ "Use" }</Button>
                    if !item.is_empty() { <MenuButton label="Actions" items={menu} /> }
                </div></td>
            </tr>
        }
    };
    let all = page.all();
    let any_tasks = all.iter().any(|target| !page.tasks_for(target).is_empty());
    let (every, refreshed) = (all.clone(), all.clone());
    html! {
        <section class="stack" aria-label="Computers">
            <div class="toolbar">
                <Button size="md" icon={&ADD} disabled={busy} onclick={move |_| { page.op.error.set(String::new()); page.notice.set(String::new()); page.adding.set(true); }}>{ "Add computer" }</Button>
                <Button size="md" kind="tertiary" disabled={busy} onclick={find_computers}>{ "Import from SSH configuration…" }</Button>
                if any_tasks { <Button size="md" kind="tertiary" disabled={busy} onclick={move |_| open_tasks(every.clone())}>{ "Update all…" }</Button> }
                <Button size="md" kind="ghost" icon={&RENEW} onclick={move |_| refreshed.iter().for_each(|target| page.read(target))}>{ "Refresh" }</Button>
            </div>
            if busy && !adding { { loading(label.clone()) } }
            if !adding { <ErrorNotice error={error.clone()} title="That didn’t work" /> }
            if !page.notice.get().is_empty() { <p role="status" class="feedback">{ page.notice.get() }</p> }
            if !page.results.get().is_empty() {
                <dl class="details-list" role="status" aria-label="Update results">
                    { for page.results.get().iter().map(|line| html! {
                        <div key={line.name.clone()} class="details-row"><dt>{ line.name.clone() }</dt>
                            <dd>if line.error.is_empty() { { line.done.clone() } } else { <LongText><strong class="risk">{ "Not updated" }</strong>{ format!(" · {}", line.error) }</LongText> }</dd></div>
                    }) }
                </dl>
            }
            <TableContainer title="Computers" label="Computers" description="Choose Use, or the number of runners, to manage a computer’s runners. The bar at the top always shows the chosen one."
                head={["Computer", "App version", "Runners", "Actions"].map(head).into_iter().collect::<Html>()}>
                { for all.into_iter().map(row) }
            </TableContainer>
            <Accordion title="What another computer needs">
                <ul class="plain-list">
                    <li>{ "Linux or macOS with GitHub Runner Manager in the same version as here. On Ubuntu 24.04 and 26.04 it is installed or updated from here if it is missing or too old; on other systems install the " }<code>{ "ghrunner" }</code>{ " command or the desktop app there yourself. After that, update it with Update app." }</li>
                    <li>{ "SSH sign-in with a key, so " }<code>{ "ssh" }</code>{ " with this address works in a terminal without asking anything." }</li>
                    <li>{ "Root, or an account that can run " }<code>{ "sudo" }</code>{ " without a password, to change runners. Without it you can only look." }</li>
                </ul>
                <p class="helper">{ "Your GitHub accounts stay on this computer. Adding or removing a runner sends the other computer one token for that step, valid for an hour. Only add computers you trust." }</p>
            </Accordion>
            if props.visible {
                if adding { { add_dialog(page) } }
                { renaming.get().map(|renamed| rename_dialog(page, renaming, renamed)).unwrap_or_default() }
                { page.missing.get().map(|missing| missing_dialog(page, missing)).unwrap_or_default() }
                { updating.get().map(|chosen| update_dialog(page, updating, chosen)).unwrap_or_default() }
                { found.get().map(|list| import_dialog(page, found, list)).unwrap_or_default() }
                { update.get().map(|(address, answer)| {
                    let (version, current) = (answer.version.clone(), answer.current.clone());
                    let target = address.clone();
                    let install = move |()| {
                        let (target, answer) = (target.clone(), answer.clone());
                        update.set(None);
                        page.run(format!("Updating {}. This can take a few minutes…", page.name_of(&target)), async move {
                            install_update_of(&target, &answer).await?;
                            page.read_after_change(&target);
                            page.notice.set(format!("{} now runs GitHub Runner Manager {}.", page.name_of(&target), answer.version));
                            Ok(())
                        });
                    };
                    html! {
                        <Dialog size="sm" heading={format!("Update the app on {}", page.name_of(&address))} primary="Install update" onclose={move |()| update.set(None)} onsubmit={install}>
                            <p>{ format!("Installs GitHub Runner Manager {version} over {current}. The release signature is verified on that computer. Its runners and settings are not changed, and running jobs continue.") }</p>
                        </Dialog>
                    }
                }).unwrap_or_default() }
            }
        </section>
    }
}

fn app_version(info: Option<&Info>, onupdates: Option<Callback<()>>) -> Html {
    let Some(info) = info else { return html! { <span class="cell-detail">{ "Connecting…" }</span> } };
    if info.problem.contains(TOO_OLD) {
        return tag("red", "Too old to be managed");
    }
    if info.problem.contains(NOT_INSTALLED) {
        return tag("red", "Not installed");
    }
    if !info.problem.is_empty() {
        return html! { <>{ tag("red", "No connection") }<LongText class="cell-detail">{ info.problem.clone() }</LongText></> };
    }
    if info.version.is_empty() {
        return html! { <span class="cell-detail">{ "Connecting…" }</span> };
    }
    let status = info.update.as_ref().map_or("", |update| &update.status);
    let state = match &info.update {
        Some(update) if status == "available" => html! { <span class="cell-detail cell-detail--warning">{ format!("Update available: {}", update.version) }</span> },
        _ if status == "up_to_date" => html! { <span class="cell-detail">{ "Up to date" }</span> },
        _ if !info.update_problem.is_empty() => html! { <LongText class="cell-detail">{ format!("Couldn’t check for updates: {}", info.update_problem) }</LongText> },
        _ if info.loading => html! { <span class="cell-detail">{ "Checking for updates…" }</span> },
        _ => Html::default(),
    };
    let open = onupdates.filter(|_| status == "available");
    html! { <>{ info.version.clone() }{ state }if let Some(open) = open { <button type="button" class="link-button cell-detail" onclick={move |_| open.emit(())}>{ "Open Application updates" }</button> }</> }
}

fn add_dialog(page: Page) -> Html {
    let (wanted, label) = (page.address.get().trim().to_owned(), page.name.get().trim().to_owned());
    let listed = page.computers.get().contains(&wanted);
    let known = listed || (!wanted.is_empty() && page.taken(&wanted, None));
    let label_taken = !label.is_empty() && page.taken(&label, None);
    let busy = page.op.is_busy();
    let ready = !busy && !wanted.is_empty() && !known && !label_taken;
    let submit = move |()| if ready { page.check(wanted.clone(), true, label.clone()) };
    html! {
        <Dialog size="sm" heading="Add a computer" primary="Add" secondary={if busy { "Continue in background" } else { "Cancel" }} enter=true disabled={!ready} onclose={move |()| page.adding.set(false)} onsubmit={submit}>
            <div class="stack">
                <TextInput id="computer-address" label="SSH address" placeholder="laptop or user@host" value={page.address.get()} first=true helper="A name from your SSH configuration, user@host, or ssh://user@host:2222."
                    invalid={if listed { "This computer is already in the list." } else if known { "Another computer already uses this name." } else { "" }} onchange={move |value| page.address.set(value)} />
                <TextInput id="computer-label" label="Name (optional)" placeholder="Build server" max={40} value={page.name.get()} helper="Shown only in this app. Leave empty to show the address."
                    invalid={if label_taken { "Another computer already uses this name." } else { "" }} onchange={move |value| page.name.set(value)} />
                if busy { { loading(page.op.busy.get()) } }
                <ErrorNotice error={page.op.error.get()} title="That didn’t work" />
            </div>
        </Dialog>
    }
}

fn rename_dialog(page: Page, renaming: S<Option<(String, String)>>, (address, typed): (String, String)) -> Html {
    let name = typed.trim().to_owned();
    let taken = !name.is_empty() && page.taken(&name, Some(&address));
    let (of, target) = (address.clone(), address.clone());
    let submit = move |()| {
        if let Some(rename) = page.rename.get().filter(|_| !taken) {
            rename.emit((of.clone(), name.clone()));
            renaming.set(None);
        }
    };
    html! {
        <Dialog size="sm" heading={format!("Rename {}", page.name_of(&address))} primary="Save" disabled={taken} enter=true onclose={move |()| renaming.set(None)} onsubmit={submit}>
            <TextInput id="computer-name" label="Name" max={40} value={typed} placeholder={address.clone()} helper={format!("Shown only in this app. Leave empty to show the address, {address}.")} first=true
                invalid={if taken { "Another computer already uses this name." } else { "" }} onchange={move |value| renaming.set(Some((target.clone(), value)))} />
        </Dialog>
    }
}

fn missing_dialog(page: Page, missing: Missing) -> Html {
    let shown = page.name_of(&missing.address);
    let (close, submit) = (move |()| page.missing.set(None), move |()| page.install_missing());
    const HOW: &str = "For Ubuntu 24.04 and 26.04. The release is verified on this computer, sent over SSH and installed with APT, as root or with sudo without a password.";
    if missing.product == "installed" {
        return html! {
            <Dialog key="update" size="sm" heading={format!("Update the app on {shown}")} primary="Install update" onclose={close} onsubmit={submit}>
                <div class="stack">
                    <p>{ "GitHub Runner Manager there is too old to be managed from here. This installs the version you use here over it. Its runners and settings are not changed, and running jobs continue." }</p>
                    <p class="helper">{ HOW }</p>
                </div>
            </Dialog>
        };
    }
    let product = missing.product.clone();
    html! {
        <Dialog key="install" size="sm" heading={format!("Install GitHub Runner Manager on {shown}")} primary="Install" onclose={close} onsubmit={submit}>
            <div class="stack">
                <p>{ "The SSH connection works, but the app is not installed there yet. Choose what to install:" }</p>
                <RadioGroup legend="Install" name="install-product" value={product} first=true onchange={move |product| page.missing.set(Some(Missing { product, ..missing.clone() }))}
                    items={vec![("install-cli".into(), choice("cli", "Command-line tool, for servers")), ("install-desktop".into(), choice("desktop", "Desktop app, for computers with a screen"))]} />
                <p class="helper">{ format!("{HOW} You can manage its runners from here with either one.") }</p>
            </div>
        </Dialog>
    }
}

fn update_dialog(page: Page, updating: S<Option<Updating>>, chosen: Updating) -> Html {
    let offered: Vec<Task> = chosen.targets.iter().flat_map(|target| page.tasks_for(target)).collect();
    let tasks: Vec<Task> = offered.iter().filter(|task| !chosen.skipped.contains(&task.key())).cloned().collect();
    let runs = |task: &Task| matches!(task.what, What::Runners(_));
    let at_risk: Vec<String> = tasks.iter().filter(|task| runs(task)).flat_map(|task| {
        let info = page.info(&task.address).unwrap_or_default();
        info.outdated().iter().filter(|runner| runner.job_at_risk()).map(|runner| format!("{} · {}", page.shown(&task.address), runner.name())).collect::<Vec<_>>()
    }).collect();
    let at_risk = at_risk.join(", ");
    let force = chosen.forced.as_ref() == Some(&at_risk); // asked again when other runners are busy
    let none = tasks.is_empty();
    let submit = move |()| {
        updating.set(None);
        page.apply_updates(tasks.clone(), force);
    };
    let checking = chosen.targets.iter().any(|target| page.info(target).is_some_and(|info| info.loading));
    let line = |(index, task): (usize, &Task)| {
        let (key, before) = (task.key(), chosen.clone());
        let onchange = {
            let key = key.clone();
            move |on: bool| updating.set(Some(Updating { skipped: toggled(&before.skipped, &key, !on), ..before.clone() }))
        };
        html! { <Checkbox {key} id={format!("update-task-{index}")} label={task.text.clone()} checked={!chosen.skipped.contains(&task.key())} first={index == 0} {onchange} /> }
    };
    let (before, risk) = (chosen.clone(), at_risk.clone());
    html! {
        <Dialog size="sm" danger={force} scrolling={offered.len() > 6} heading="Update" primary="Update selected" disabled={none} onclose={move |()| updating.set(None)} onsubmit={submit}>
            <div class="stack">
                { checkbox_group("Choose what to update", offered.iter().enumerate().map(line).collect()) }
                if offered.is_empty() { <p>{ "Everything is up to date." }</p> }
                if checking { { loading("Checking what runs there now…") } }
                <p class="helper">{ "Updating the app leaves its runners and their jobs running. A runner restarts to update; one that is running a job is left unchanged unless you cancel its job below. Where both are chosen, the app goes first and the runners get the version it brings." }</p>
                if offered.iter().any(runs) {
                    <Checkbox id="update-force" label="Cancel any running job on these runners and update anyway" checked={force}
                        helper={if at_risk.is_empty() { "None of them runs a job now.".to_owned() } else { format!("Running a job now: {at_risk}.") }}
                        onchange={move |on: bool| updating.set(Some(Updating { forced: on.then(|| risk.clone()), ..before.clone() }))} />
                }
                if offered.iter().any(|task| task.address.is_empty()) { <p class="helper">{ "This computer asks for administrator authorization." }</p> }
            </div>
        </Dialog>
    }
}

fn import_dialog(page: Page, found: S<Option<(Vec<String>, Vec<String>)>>, (all, chosen): (Vec<String>, Vec<String>)) -> Html {
    let picked = chosen.clone();
    let submit = move |()| {
        page.computers.change(|list| list.extend(picked.iter().filter(|item| !list.contains(item)).cloned().collect::<Vec<_>>()));
        page.op.error.set(String::new());
        page.notice.set(format!("Added {}.", picked.join(", ")));
        found.set(None);
    };
    let line = |(index, item): (usize, &String)| {
        let (all, chosen, name) = (all.clone(), chosen.clone(), item.clone());
        html! {
            <Checkbox key={item.clone()} id={format!("found-computer-{index}")} label={item.clone()} checked={chosen.contains(item)} first={index == 0}
                onchange={move |on| found.set(Some((all.clone(), toggled(&chosen, &name, on))))} />
        }
    };
    html! {
        <Dialog size="sm" scrolling={all.len() > 8} heading="Import from SSH configuration" primary="Add selected" disabled={chosen.is_empty()} onclose={move |()| found.set(None)} onsubmit={submit}>
            { checkbox_group("Computers in ~/.ssh/config that are not in the list yet", all.iter().enumerate().map(line).collect()) }
        </Dialog>
    }
}
