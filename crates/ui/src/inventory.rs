//! Every runner of a repository or organization, on any computer, as GitHub reports it.


use web_sys::Url;
use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::dialogs::*;
use crate::overlay::*;
use crate::shared::*;
use crate::state::*;

/// The headings, and the classes of the columns the smallest window has no room for.
pub const COLUMNS: [(&str, &str); 6] = [("Runner", ""), ("OS", "os-cell"), ("GitHub status", ""), ("Activity", ""), ("Version", "os-cell"), ("Labels", "")];

fn name_of(item: &InventoryItem) -> String {
    item.name.clone().unwrap_or_else(|| item.id.to_string())
}

fn cells(item: &InventoryItem) -> [String; 6] {
    let unknown = |text: Option<String>| text.filter(|text| !text.is_empty()).unwrap_or_else(|| t("Unknown").into());
    let activity = if item.busy { t("Busy") } else if item.status.as_deref() == Some("online") { t("Idle") } else { "–" };
    [
        name_of(item),
        unknown(item.os.clone()),
        unknown(item.status.clone()),
        activity.into(),
        unknown(Some(item.version.clone())),
        item.labels.iter().map(|label| label.name.as_str()).collect::<Vec<_>>().join(", "),
    ]
}

/// The owner and name a repository was given as, also as its page on github.com.
fn repository(text: &str) -> Option<String> {
    if !text.contains("://") {
        return Some(text.into());
    }
    let url = Url::new(text).ok()?;
    let plain = url.protocol() == "https:" && url.host() == "github.com" && [url.username(), url.password(), url.search(), url.hash()].iter().all(String::is_empty);
    let path = url.pathname();
    let path = path.strip_prefix('/').unwrap_or(&path);
    plain.then(|| path.strip_suffix('/').unwrap_or(path).to_owned())
}

#[derive(Clone, Default, PartialEq)]
struct Query {
    scope: String,
    target: String,
    request: usize,
}

#[derive(Properties, PartialEq)]
pub struct InventoryProps {
    pub profile: AttrValue,
}

#[component]
pub fn Inventory(props: &InventoryProps) -> Html {
    let scope = use_s(|| "repo".to_owned());
    let target = use_d::<String>();
    let query = use_d::<Query>();
    let records = use_d::<Vec<InventoryItem>>();
    let status = use_d::<&'static str>(); // loading, ready or error, once something was asked
    let error = use_d::<String>();
    let inspected = use_d::<Option<i64>>();
    let choices = use_d::<Vec<Resource>>();
    let discovering = use_d::<bool>();
    let undiscovered = use_d::<bool>();
    let manual = use_d::<bool>();
    let target_error = use_d::<String>();
    let paging = use_s(|| (1usize, 25usize));
    let batch = use_d::<Option<(&'static str, Vec<InventoryItem>)>>();
    let filter = use_d::<String>();
    let state = use_d::<String>();
    let sort = use_d::<Option<(usize, bool)>>(); // the column, and whether downwards
    let selected = use_d::<Vec<String>>();
    let profile = props.profile.clone();

    use_live((scope.get(), profile.clone(), manual.get()), move |(scope, profile, manual), live| {
        if *manual {
            return;
        }
        choices.quiet(Vec::new());
        undiscovered.quiet(false);
        discovering.set(true);
        let repository = scope == "repo";
        let asked = crate::calls::inventory(profile, if repository { "repositories" } else { "organizations" }, "", "");
        go(async move {
            let answer = asked.await;
            if !live.on() {
                return;
            }
            undiscovered.quiet(answer.is_err());
            discovering.quiet(false);
            let resource = |item: InventoryItem| Resource { name: if repository { item.full_name } else { item.login }, private: repository.then_some(item.private) };
            choices.set(answer.unwrap_or_default().into_iter().map(resource).filter(|item| !item.name.is_empty()).collect());
        });
    });
    use_live((profile.clone(), query.get()), move |(profile, query), live| {
        if query.target.is_empty() {
            return;
        }
        error.quiet(String::new());
        status.set("loading");
        let asked = crate::calls::inventory(profile, "runners", &query.scope, &query.target);
        go(async move {
            let answer = asked.await;
            if !live.on() {
                return;
            }
            match answer {
                Ok(read) => {
                    paging.quiet((1, paging.get().1));
                    // The table starts again, as after another choice.
                    filter.quiet(String::new());
                    state.quiet(String::new());
                    sort.quiet(None);
                    selected.quiet(Vec::new());
                    records.quiet(read);
                    status.set("ready");
                }
                Err(failure) => {
                    error.quiet(failure);
                    status.set("error");
                }
            }
        });
    });
    let refresh = move |_: MouseEvent| query.change(|query| query.request += 1);
    // Keeps the list, its page and an open dialog in place; a change made meanwhile to another target is not shown here.
    {
        let profile = profile.clone();
        use_after_change(Callback::from(move |()| {
            let asked = query.get();
            if status.get() != "ready" {
                return;
            }
            let read = crate::calls::inventory(&profile, "runners", &asked.scope, &asked.target);
            go(async move {
                if let Ok(read) = read.await
                    && query.get() == asked
                {
                    records.set(read);
                }
            });
        }));
    }
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        // The button stays enabled while loading so keyboard focus stays on it; repeat submits are ignored.
        if status.get() == "loading" {
            return;
        }
        let (scope, typed) = (scope.get(), target.get());
        let name = if scope == "repo" { repository(typed.trim()) } else { Some(typed.trim().to_owned()) };
        target_error.set(if name.is_none() { t("Enter an HTTPS repository URL on github.com, or use owner/repository.").into() } else { String::new() });
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            inspected.quiet(None);
            query.set(Query { scope, target: name, request: query.get().request + 1 });
        }
    };

    let is_repo = scope.get() == "repo";
    let shown_query = query.get();
    let all = records.get();
    let table = || {
        let mut rows: Vec<(String, [String; 6])> = all.iter().filter(|item| match state.get().as_str() {
            "idle" => item.status.as_deref() == Some("online") && !item.busy,
            "busy" => item.busy,
            "" => true,
            status => item.status.as_deref() == Some(status),
        }).map(|item| (item.id.to_string(), cells(item))).filter(|(_, cells)| matches(&cells.join(" "), &filter.get())).collect();
        if let Some((column, down)) = sort.get() {
            rows.sort_by(|a, b| {
                let order = natural(&a.1[column], &b.1[column]);
                if down { order.reverse() } else { order }
            });
        }
        let (page, size) = paging.get();
        let page = page.min(rows.len().div_ceil(size).max(1));
        let ids: Vec<String> = rows.iter().map(|(id, _)| id.clone()).collect();
        let picked = ids.iter().filter(|id| selected.get().contains(id)).count();
        let every = picked > 0 && picked == ids.len();
        let chosen: Vec<InventoryItem> = all.iter().filter(|item| selected.get().contains(&item.id.to_string())).cloned().collect();
        let none = chosen.is_empty();
        let count = |test: fn(&InventoryItem) -> bool| all.iter().filter(|item| test(item)).count();
        let description = tr!("{0} runners · {1} online · {2} offline · {3} busy", all.len(), count(|item| item.status.as_deref() == Some("online")), count(|item| item.status.as_deref() == Some("offline")), count(|item| item.busy));
        let description = description + &shown_of(rows.len(), all.len());
        let hidden = chosen.iter().filter(|item| !ids.contains(&item.id.to_string())).count();
        let ask = |kind: &'static str| {
            let chosen = chosen.clone();
            move |_: MouseEvent| batch.set(Some((kind, chosen.clone())))
        };
        let toolbar = html! {
            <>
                { table_toolbar("runners table toolbar", html! {
                    <>
                        <TableSearch label={t("Filter runners")} value={filter.get()} onchange={move |text| { paging.quiet((1, paging.get().1)); filter.set(text); }} />
                        { table_filter("github-state", t("Filter runners by status"), state.get(), [("", t("All statuses")), ("online", t("Online")), ("idle", t("Idle")), ("busy", t("Busy")), ("offline", t("Offline"))].map(|(value, text)| choice(value, text)).into(),
                            move |value| { paging.quiet((1, paging.get().1)); state.set(value); }) }
                        <Button kind="ghost" icon={&RENEW} onclick={refresh}>{ t("Refresh") }</Button>
                    </>
                }) }
                <div class="toolbar bulk-bar" role="group" aria-label={t("Change selected runners")}>
                    <span class="helper">{ if none { t("Select runners to change them together:").into() } else if hidden > 0 { tr!("{0} selected, {1} not shown:", chosen.len(), hidden) } else { tr!("{0} selected:", chosen.len()) } }</span>
                    <Button size="sm" kind="ghost" disabled={none} onclick={ask("labels")}>{ t("Edit labels…") }</Button>
                    <Button size="sm" kind="danger--ghost" disabled={none} onclick={ask("delete")}>{ t("Delete on GitHub…") }</Button>
                </div>
            </>
        };
        let toggle_all = move |_| selected.set(if picked > 0 { selected.get().into_iter().filter(|id| !ids.contains(id)).collect() } else { selected.get().into_iter().chain(ids.iter().cloned()).collect() });
        let heads = html! {
            <>
                <th aria-live="off" scope="col" class="cds--table-column-checkbox"><RowBox id="select-all" name="select-all" label={t("Select all runners in the list")} checked={every} some={picked > 0 && !every} onchange={toggle_all} /></th>
                { for COLUMNS.iter().enumerate().map(|(index, (text, class))| {
                    let (down, next) = sorting(sort.get(), index);
                    html! { <SortHead key={index} text={t(text)} class={*class} {down} onclick={move |_| sort.set(next)} /> }
                }) }
            </>
        };
        let row = |(id, cells): &(String, [String; 6])| {
            let (picked, number) = (id.clone(), id.parse::<i64>().unwrap_or_default());
            html! {
                <tr key={id.clone()}>
                    <td class="cds--table-column-checkbox" aria-live="off">
                        <RowBox id={format!("select-row-{id}")} name="select-row" label={tr!("Select {0}", cells[0])} checked={selected.get().contains(id)} onchange={move |on| selected.set(toggled(&selected.get(), &picked, on))} />
                    </td>
                    <td><button type="button" class="link-button" onclick={move |_| inspected.set(Some(number))}>{ cells[0].clone() }</button></td>
                    { for (1..5).map(|index| html! { <td class={classes!("short-cell", COLUMNS[index].1)}>{ cells[index].clone() }</td> }) }
                    <td><LongText>{ cells[5].clone() }</LongText></td>
                </tr>
            }
        };
        html! {
            <TableContainer title={shown_query.target.clone()} {description} label="runners" class="cds--data-table--sort cds--data-table--visible-overflow-menu" {toolbar} head={heads}
                footer={if rows.len() > 25 { html! { <Pagination {page} {size} sizes={vec![25, 50, 100]} total={rows.len()} onchange={move |next| paging.set(next)} /> } } else { Html::default() }}>
                if rows.is_empty() { <tr><td colspan="7">{ t("No runners match the search and filter.") }</td></tr> }
                <>{ for rows.iter().skip((page - 1) * size).take(size).map(row) }</>
            </TableContainer>
        }
    };
    let batch_dialog = |(kind, runners): (&'static str, Vec<InventoryItem>)| {
        let Query { scope, target, .. } = query.get();
        if kind == "labels" {
            let runners: Vec<LabelTarget> = runners.iter().map(|item| LabelTarget { id: item.id.to_string(), name: name_of(item), scope: scope.clone(), target: target.clone(), labels: item.labels.clone() }).collect();
            return html! { <BulkLabels {runners} account={profile.clone()} onclose={move |_| batch.set(None)} /> };
        }
        let tasks: Vec<BatchTask> = runners.iter().map(|item| {
            let (account, scope, target, id) = (profile.clone(), scope.clone(), target.clone(), item.id.to_string());
            batch_task(name_of(item), false, move |_| delete_remote_runner(&account, &scope, &target, &id), |_| Vec::new())
        }).collect();
        html! {
            <BatchDialog danger=true heading={tr!("Delete {0} on GitHub", count_of(runners.len(), "runner"))} button={t("Delete runners")} {tasks} onclose={move |_| batch.set(None)}>
                <p>{ runners.iter().map(name_of).collect::<Vec<_>>().join(", ") }</p>
                <p>{ tr!("This only unregisters them from {0}: GitHub stops sending them jobs at once and a running job is cancelled. Nothing changes on the computers that run them. For runners on a computer you manage here, use Remove in Runners instead.", target) }</p>
            </BatchDialog>
        }
    };
    let now = status.get();
    let shown_picker = if is_repo { (t("Repository"), "repositories") } else { (t("Organization"), "organizations") };
    html! {
        <section class="stack" aria-label={t("Results")}>
            <form class="stack" aria-label={t("Choose where to list runners")} onsubmit={submit}>
                <div class="form-row">
                    <div class="field field--narrow">
                        <Select id="scope" label={t("Scope")} value={scope.get()} items={vec![choice("repo", t("Repository")), choice("org", t("Organization"))]} onchange={move |value| {
                            manual.quiet(false);
                            target_error.quiet(String::new());
                            target.quiet(String::new());
                            scope.set(value);
                        }} />
                    </div>
                    <div class="field">
                        if manual.get() {
                            <TextInput id="target" label={if is_repo { t("Owner/repository") } else { t("Organization login") }} value={target.get()} required=true invalid={target_error.get()} onchange={move |value| target.set(value)}
                                helper={if is_repo { t("Paste a repository URL or enter owner/repository.") } else { t("Enter the organization login.") }} />
                        } else {
                            <ResourcePicker key={scope.get()} id="target-picker" label={shown_picker.0} kind={shown_picker.1} resources={choices.get()} loading={discovering.get()} value={target.get()} onchange={move |value| target.set(value)} />
                        }
                    </div>
                </div>
                <div class="toolbar">
                    <Button size="md" disabled={target.get().trim().is_empty()} r#type="submit">{ t("List runners") }</Button>
                    <Button size="md" kind="ghost" onclick={move |_| {
                        target.quiet(String::new());
                        target_error.quiet(String::new());
                        manual.set(!manual.get());
                    }}>{ if manual.get() { t("Search my resources") } else { t("Enter target manually") } }</Button>
                </div>
            </form>
            if undiscovered.get() && !manual.get() { { notice("warning", t("Your resources couldn’t be listed"), t("GitHub didn’t return them for this account. Choose Enter target manually to continue.")) } }
            if now.is_empty() { <EmptyState title={t("Choose a target")}><p>{ t("Pick a scope and a target above, then choose List runners.") }</p></EmptyState> }
            <ErrorNotice error={error.get()} title={t("Couldn’t list runners")} />
            if now == "loading" { { loading(t("Retrieving GitHub inventory…")) } }
            if now == "error" { <div><Button size="md" kind="tertiary" onclick={refresh}>{ t("Try again") }</Button></div> }
            if now == "ready" {
                if all.is_empty() {
                    <EmptyState title={t("No runners found")}>
                        <p>{ tr!("GitHub returned no runners for {0}. Add one from Runners.", shown_query.target) }</p>
                        <div><Button size="md" kind="tertiary" onclick={refresh}>{ t("Refresh") }</Button></div>
                    </EmptyState>
                } else {
                    { table() }
                }
            }
            { batch.get().map(batch_dialog).unwrap_or_default() }
            if let Some(runner) = inspected.get() {
                <RunnerInspection profile={profile.clone()} scope={shown_query.scope.clone()} target={shown_query.target.clone()} {runner} onclose={move |()| inspected.set(None)} />
            }
        </section>
    }
}

#[derive(Properties, PartialEq)]
struct RunnerInspectionProps {
    profile: AttrValue,
    scope: AttrValue,
    target: AttrValue,
    runner: i64,
    onclose: Callback<()>,
}

#[component]
fn RunnerInspection(props: &RunnerInspectionProps) -> Html {
    let details = use_d::<Option<RunnerDetails>>();
    let error = use_d::<String>();
    let groups = use_d::<Vec<InventoryItem>>();
    let group = use_d::<String>();
    let confirming = use_d::<bool>();
    let busy = use_d::<bool>();
    let feedback = use_d::<String>();
    let (profile, scope, target, id) = (props.profile.clone(), props.scope.clone(), props.target.clone(), props.runner);
    let in_groups = scope != "repo";
    use_live((profile.clone(), scope.clone(), target.clone(), id), move |(profile, scope, target, id), live| {
        let asked = inspect_runner(profile, scope, target, &id.to_string());
        let listed = in_groups.then(|| crate::calls::groups(profile, scope, target));
        let still = live.clone();
        go(async move {
            match asked.await {
                _ if !live.on() => {}
                Ok(read) => details.set(Some(read)),
                Err(failure) => error.set(failure),
            }
        });
        if let Some(listed) = listed {
            go(async move {
                if let Ok(read) = listed.await
                    && still.on()
                {
                    groups.set(read);
                }
            });
        }
    });
    let act = move |call: Call<serde_json::Value>, done: String, close: Option<Callback<()>>| {
        error.quiet(String::new());
        feedback.quiet(String::new());
        busy.set(true);
        go(async move {
            let answer = call.await;
            busy.quiet(false);
            match (answer, close) {
                (Err(failure), _) => error.set(failure),
                (Ok(_), Some(close)) => close.emit(()),
                (Ok(_), None) => feedback.set(done),
            }
        });
    };
    let group_name = groups.get().iter().find(|item| item.id.to_string() == group.get()).and_then(|item| item.name.clone());
    let moving = {
        let (profile, scope, target) = (profile.clone(), scope.clone(), target.clone());
        move |_| {
            let to = group.get().parse().unwrap_or_default();
            act(set_runner_group(&profile, &scope, &target, to, id, true), tr!("Moved to {0}", group_name.as_deref().unwrap_or(t("the group"))), None);
        }
    };
    let deleting = {
        let (scope, target, onclose) = (scope.clone(), target.clone(), props.onclose.clone());
        move |_| act(delete_remote_runner(&profile, &scope, &target, &id.to_string()), String::new(), Some(onclose.clone()))
    };
    let shown = details.get();
    let or = |text: &str, other: &str| if text.is_empty() { other.to_owned() } else { text.to_owned() };
    let content = shown.as_ref().map(|details| {
        let labels: Vec<String> = details.labels.iter().map(|label| format!("{} ({})", label.name, label.r#type)).collect();
        let offered: Vec<Choice> = [choice("", t("Choose a group"))].into_iter().chain(groups.get().iter().map(|item| choice(item.id.to_string(), name_of(item)))).collect();
        html! {
            <>
                <dl class="details-list">
                    <dt>{ t("Runner ID") }</dt><dd>{ id }</dd>
                    <dt>{ t("Operating system") }</dt><dd>{ or(&details.os, t("Unknown")) }</dd>
                    <dt>{ t("GitHub status") }</dt><dd>{ details.status.clone() }</dd>
                    <dt>{ t("Activity") }</dt><dd>{ if details.busy { t("Busy") } else if details.status == "online" { t("Idle") } else { t("Unavailable") } }</dd>
                    if !details.version.is_empty() { <dt>{ t("Runner version") }</dt><dd>{ details.version.clone() }</dd> }
                    if let Some(ephemeral) = details.ephemeral { <dt>{ t("Ephemeral") }</dt><dd>{ if ephemeral { t("Yes") } else { t("No") } }</dd> }
                    <dt>{ t("Labels") }</dt><dd>if labels.is_empty() { { t("None") } } else { <ul class="name-list">{ for labels.iter().map(|label| html! { <li key={label.clone()}>{ label.clone() }</li> }) }</ul> }</dd>
                </dl>
                if in_groups && offered.len() > 1 {
                    <div class="form-row">
                        <div class="field"><Select id="runner-move-group" label={t("Move to runner group")} value={group.get()} items={offered} onchange={move |value| group.set(value)} /></div>
                        <div class="toolbar"><Button size="md" kind="tertiary" disabled={busy.get() || group.get().is_empty()} onclick={moving}>{ t("Move") }</Button></div>
                    </div>
                }
                if !confirming.get() {
                    <div class="toolbar"><Button size="sm" kind="danger--ghost" disabled={busy.get()} onclick={move |_| confirming.set(true)}>{ t("Delete on GitHub…") }</Button></div>
                } else {
                    <div class="stack">
                        // One text node: macOS and Windows accessibility split interpolated text into pieces.
                        <p>{ tr!("Delete {0} (runner ID {1}) from {2} {3} on GitHub? This only unregisters it: nothing changes on the computer that runs it.", details.name, id, if scope == "org" { "organization" } else { "repository" }, target) }</p>
                        <ul class="plain-list">
                            <li>{ t("GitHub stops sending it jobs at once; a running job is cancelled.") }</li>
                            <li>{ t("Its service, user and files stay; the service keeps failing until it is removed there. For a runner on a computer you manage here, use Remove in Runners instead.") }</li>
                        </ul>
                        <div class="toolbar">
                            <Button size="sm" kind="danger" disabled={busy.get()} onclick={deleting}>{ t("Delete runner") }</Button>
                            <Button size="sm" kind="ghost" disabled={busy.get()} onclick={move |_| confirming.set(false)}>{ t("Keep it") }</Button>
                        </div>
                    </div>
                }
            </>
        }
    });
    html! {
        <Dialog passive=true size="sm" heading={shown.as_ref().map_or_else(|| t("Runner details").into(), |details| details.name.clone())} label={target.clone()} onclose={props.onclose.clone()}>
            <ErrorNotice error={error.get()} title={t("Couldn’t load runner details")} />
            if shown.is_none() && error.get().is_empty() { { loading(t("Retrieving runner details…")) } }
            { content }
            if busy.get() { { loading(t("Updating GitHub…")) } }
            if !feedback.get().is_empty() { <p role="status" class="feedback">{ feedback.get() }</p> }
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_sort_as_people_read() {
        let mut names = ["runner-10", "Runner-2", "alpha", "runner-1", "2.9", "2.10", ""];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["", "2.9", "2.10", "alpha", "runner-1", "Runner-2", "runner-10"]);
    }
}
