//! The operating-system users that runners run as: who runs what, choosing one, and moving a runner to another.

use std::collections::BTreeMap;

use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::care::*;
use crate::overlay::*;
use crate::setup::waiting_text;
use crate::shared::*;
use crate::state::*;

/// What runners that share a user must have in common. Matches prepare_user in core.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Policies {
    pub standard: bool,
    pub outbound: String,
    pub rootful: bool,
}

impl Policies {
    pub fn of(request: &RunnerRequest) -> Self {
        Policies {
            standard: request.profile.as_deref() == Some("standard"),
            outbound: request.outbound.clone().unwrap_or_default(),
            rootful: request.docker == Some(true) && request.docker_rootful == Some(true),
        }
    }

    /// Why a runner with these can't join one with others.
    fn differs(&self, other: &Self) -> String {
        let mut parts = Vec::new();
        if self.standard != other.standard {
            parts.push(if other.standard { t("the Standard profile") } else { t("the Restricted profile") });
        }
        if self.outbound != other.outbound {
            parts.push(match other.outbound.as_str() {
                "" => t("no outbound limit"),
                "web" => t("outbound limited to web ports"),
                _ => t("another list of websites"),
            });
        }
        if self.rootful != other.rootful {
            parts.push(if other.rootful { t("rootful Docker") } else { t("no rootful Docker") });
        }
        parts.join(", ")
    }

    fn text(&self) -> String {
        [
            if self.standard { t("Standard") } else { t("Restricted") },
            if self.rootful { t("rootful Docker") } else { "" },
            match self.outbound.as_str() {
                "" => "",
                "web" => t("web ports only"),
                _ => t("listed websites only"),
            },
        ].iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join(" · ")
    }
}

/// One user and the runners under it.
#[derive(Clone, Debug, PartialEq)]
pub struct RunnerUser {
    pub name: String,
    pub runners: Vec<String>,
    policies: Policies,
    pub created: bool,
}

/// Every user that runs a runner here, by name.
pub fn runner_users(all: &[LocalRunner]) -> Vec<RunnerUser> {
    let mut users = BTreeMap::<&str, RunnerUser>::new();
    for runner in all.iter().filter(|runner| !runner.damaged() && !runner.removed()) {
        let (record, request) = (&runner.record, &runner.record.request);
        let user = users.entry(&request.user).or_insert_with(|| RunnerUser { name: request.user.clone(), runners: Vec::new(), policies: Policies::of(request), created: false });
        user.runners.push(request.name.clone());
        user.created |= record.user_created;
    }
    users.into_values().collect()
}

/// Runner names as people read them: numbered copies of one runner count as one entry, such as "build-1 to build-4".
pub fn grouped(names: &[String]) -> Vec<String> {
    let number = |name: &str| {
        let (base, digits) = name.rsplit_once('-')?;
        (!digits.starts_with('0')).then(|| digits.parse::<u64>().ok()).flatten().map(|number| (base.to_owned(), number))
    };
    let mut parts: Vec<(Option<(String, u64)>, &String)> = names.iter().map(|name| (number(name), name)).collect();
    parts.sort_by_key(|(part, name)| part.clone().unwrap_or_else(|| ((*name).clone(), 0)));
    let mut rows: Vec<Vec<&(Option<(String, u64)>, &String)>> = Vec::new();
    for item in &parts {
        let follows = rows.last().and_then(|row| row.last()).is_some_and(|last| match (&last.0, &item.0) {
            (Some((base, before)), Some((same, now))) => base == same && before + 1 == *now,
            _ => false,
        });
        match rows.last_mut().filter(|_| follows) {
            Some(row) => row.push(item),
            None => rows.push(vec![item]),
        }
    }
    let name = |row: &Vec<&(Option<(String, u64)>, &String)>| match row.as_slice() {
        [first, .., last] if row.len() > 2 => vec![tr!("{0} to {1} ({2})", first.1, last.1, row.len())],
        some => some.iter().map(|item| item.1.clone()).collect(),
    };
    rows.iter().flat_map(name).collect()
}

/// The users and the runners under each.
#[derive(Properties, PartialEq)]
pub struct UsersTableProps {
    pub all: Vec<LocalRunner>,
    /// Edits what the runners of this user may do.
    pub onedit: Callback<String>,
    /// Moves this runner to another user.
    pub onmove: Callback<String>,
}

#[component]
pub fn UsersTable(props: &UsersTableProps) -> Html {
    let filter = use_kept::<String>(format!("users {}", current_address()));
    let users = runner_users(&props.all);
    let actions = |user: &RunnerUser| {
        let (onedit, of) = (props.onedit.clone(), user.name.clone());
        let mut items = vec![item(t("Edit access…"), move || onedit.emit(of.clone())), Entry::Divider];
        items.extend(user.runners.iter().map(|name| {
            let (onmove, name) = (props.onmove.clone(), name.clone());
            item(tr!("Move {0} to another user…", name), move || onmove.emit(name.clone()))
        }));
        items
    };
    let shown: Vec<&RunnerUser> = users.iter().filter(|user| matches(&format!("{} {} {}", user.name, user.runners.join(" "), user.policies.text()), &filter.get())).collect();
    html! {
        <TableContainer title={tr!("Users on {0}", here())} description={t("The operating-system user each runner’s jobs run as. Runners under one user share its folder and Docker access.")}
            toolbar={table_toolbar("users table toolbar", html! { <TableSearch label={t("Search users")} value={filter.get()} onchange={move |text| filter.set(text)} /> })}
            head={[t("User"), t("Runners"), t("Access"), t("Actions")].map(head).into_iter().collect::<Html>()}>
            if shown.is_empty() { <tr><td colspan="4">{ t("No users match the search.") }</td></tr> }
            { for shown.into_iter().map(|user| html! {
                <tr key={user.name.clone()}>
                    <td class="user-cell"><strong id={format!("user-{}", user.name)}>{ user.name.clone() }</strong><span class="cell-detail">{ if user.created { t("Created by setup") } else { t("Existed before setup") } }</span></td>
                    <td><ul class="name-list">{ for grouped(&user.runners).into_iter().map(|name| html! { <li key={name.clone()}>{ name }</li> }) }</ul></td>
                    <td>{ user.policies.text() }</td>
                    <td class="actions-cell"><MenuButton label={t("Actions")} about={format!("user-{}", user.name)} items={actions(user)} /></td>
                </tr>
            }) }
        </TableContainer>
    }
}

/// Who a runner should run as.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UserChoice {
    pub existing: bool,
    pub user: String,
}

impl UserChoice {
    /// An existing user without a name yet; a new one gets a name by itself.
    pub fn unnamed(&self) -> bool {
        self.existing && self.user.trim().is_empty()
    }
}

#[derive(Properties, PartialEq)]
pub struct UserPickerProps {
    /// Starts the id and name of each field.
    pub id: &'static str,
    pub legend: AttrValue,
    pub all: Vec<LocalRunner>,
    /// A user that is not offered: the one a runner leaves.
    #[prop_or_default]
    pub without: AttrValue,
    /// The user the runner has now, which always fits.
    #[prop_or_default]
    pub own: AttrValue,
    pub value: UserChoice,
    pub policies: Policies,
    /// The name of a new user when none is typed.
    #[prop_or_default]
    pub placeholder: AttrValue,
    #[prop_or_default]
    pub disabled: bool,
    #[prop_or_default]
    pub first: bool,
    pub onchange: Callback<UserChoice>,
}

/// A new user, one that already runs runners, or any other by name.
#[component]
pub fn UserPicker(props: &UserPickerProps) -> Html {
    let id = props.id;
    let users: Vec<RunnerUser> = runner_users(&props.all).into_iter().filter(|user| *user.name != *props.without).collect();
    let now = props.value.clone();
    let listed = users.iter().any(|user| user.name == now.user);
    let typing = use_s(|| now.existing && !now.user.is_empty() && !listed); // a typed name may pass one in the list
    let other = now.existing && (typing.get() || !listed);
    let value = if !now.existing { "new".to_owned() } else if other { "other".into() } else { format!("user:{}", now.user) };
    let mut items = vec![(AttrValue::from(format!("{id}-new")), choice("new", t("A new dedicated user (recommended)")))];
    items.extend(users.iter().enumerate().map(|(index, user)| {
        let differs = if *user.name == *props.own { String::new() } else { props.policies.differs(&user.policies) };
        let mut item = choice(format!("user:{}", user.name), user.name.clone());
        let runs = tr!("Runs {0}", grouped(&user.runners).join(", "));
        item.disabled = !differs.is_empty();
        item.detail = if item.disabled { tr!("{0}. Can’t be shared: it has {1}", runs, differs).into() } else { runs.into() };
        (AttrValue::from(format!("{id}-{index}")), item)
    }));
    items.push((format!("{id}-existing").into(), choice("other", if users.is_empty() { t("An existing user: checked first for administrator rights, a login shell, a password and sudo rules") } else {
        t("An existing user not listed here: checked first for administrator rights, a login shell, a password and sudo rules") })));
    let picked = {
        let onchange = props.onchange.clone();
        move |value: String| {
            typing.quiet(value == "other");
            let user = value.strip_prefix("user:").unwrap_or_default().to_owned();
            onchange.emit(UserChoice { existing: value != "new", user });
        }
    };
    let typed = {
        let (onchange, existing) = (props.onchange.clone(), now.existing);
        move |user: String| onchange.emit(UserChoice { existing, user })
    };
    html! {
        <>
            <RadioGroup legend={props.legend.clone()} name={id} {value} {items} first={props.first} disabled={props.disabled} onchange={picked} />
            if now.existing { <p class="description">{ t("Runners that share a user share its folder access, Docker access and login and outbound policies. Removing one of them keeps the user and that access until the last runner using it is removed. Use separate users for different policies, and separate virtual machines for jobs that must be isolated from each other.") }</p> }
            if !now.existing || other {
                <TextInput id={format!("{id}-name")} label={if now.existing { t("Existing user name") } else { t("New user name") }} value={now.user.clone()} disabled={props.disabled}
                    placeholder={if now.existing { AttrValue::default() } else { props.placeholder.clone() }} onchange={typed} />
            }
        </>
    }
}

/// The name setup gives a runner's own user. Matches default_user_on in core.
pub fn suggested(os: &str, name: &str) -> String {
    let name = name.to_lowercase().replace(['.', '_'], "-");
    let (skip, take) = if os == "windows" { (name.chars().count().saturating_sub(16), 16) } else { (0, 27) };
    let name: String = name.chars().skip(skip).take(take).collect();
    format!("ghr-{}", if skip > 0 { name.trim_start_matches('-') } else { &name }).trim_end_matches('-').to_owned()
}

#[derive(Properties, PartialEq)]
pub struct EditUserProps {
    pub user: AttrValue,
    pub all: Vec<LocalRunner>,
    pub host: RunnerDefaults,
    /// Whether it changed.
    pub onclose: Callback<bool>,
}

/// Changes what runners of one user share, for all of them at once: first the choices, then what they change.
#[component]
pub fn EditUser(props: &EditUserProps) -> Html {
    let runners: Vec<&LocalRunner> = props.all.iter().filter(|runner| !runner.damaged() && !runner.removed() && *runner.record.request.user == *props.user).collect();
    let now = runners.first().map(|runner| runner.record.request.clone()).unwrap_or_default();
    let risky = runners.iter().any(|runner| runner.job_at_risk());
    let (standard, docker, outbound) = (use_s(|| now.profile.as_deref() == Some("standard")), use_s(|| docker_of(&now).to_owned()), use_s(|| now.outbound.clone().unwrap_or_default()));
    let plan = use_d::<Option<Vec<ReviewItem>>>();
    let (force, refused, busy, error) = (use_d::<bool>(), use_d::<bool>(), use_d::<bool>(), use_d::<String>());
    let steps = use_progress(&props.user);
    let reviewing = plan.get().is_some();
    let to = RunnerRequest {
        user: props.user.to_string(),
        profile: Some(if standard.get() { "standard" } else { "restricted" }.into()),
        docker: Some(docker.get() != "none"),
        docker_rootful: Some(docker.get() == "rootful"),
        outbound: Some(outbound.get()),
        ..RunnerRequest::default()
    };
    let submit = {
        let onclose = props.onclose.clone();
        move |()| {
            let (to, onclose) = (to.clone(), onclose.clone());
            error.quiet(String::new());
            busy.set(true);
            go(async move {
                if !reviewing {
                    match plan_edit_user(&to).await {
                        Ok(items) => plan.quiet(Some(items)),
                        Err(failure) => error.quiet(failure),
                    }
                    return busy.set(false);
                }
                steps.quiet(Vec::new());
                match edit_user(&to, force.get()).await {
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
        let onclose = props.onclose.clone();
        move |()| if !busy.get() { onclose.emit(!steps.get().is_empty()) }
    };
    let back = {
        let close = close.clone();
        move |()| {
            if reviewing && !busy.get() {
                error.quiet(String::new());
                plan.set(None);
            } else {
                close(());
            }
        }
    };
    let ask_force = risky || refused.get();
    html! {
        <Dialog scrolling=true danger={reviewing && force.get()} heading={tr!("Edit access of {0}{1}", props.user, on_computer())} label={if reviewing { t("Step 2 of 2") } else { t("Step 1 of 2") }}
            primary={if reviewing { t("Apply") } else { t("Next") }} secondary={if reviewing { t("Back") } else { t("Cancel") }}
            disabled={busy.get() || (reviewing && ask_force && !force.get())} onsecondary={Some(Callback::from(back))} onclose={close} onsubmit={submit}>
            <div class="stack">
                if let Some(plan) = plan.get() {
                    { plan_list(&plan, t("What this changes")) }
                    if ask_force { <Checkbox id="edit-user-force" label={t("Cancel running jobs of these runners and continue")} checked={force.get()} disabled={busy.get()} onchange={move |on| force.set(on)} /> }
                    { step_list(&steps.get(), t("Progress")) }
                } else {
                    <p>{ tr!("These settings apply to every runner under this user: {0}.", grouped(&runners.iter().map(|runner| runner.name().to_owned()).collect::<Vec<_>>()).join(", ")) }</p>
                    <ProfileField id="edit-user-profile" standard={standard.get()} os={props.host.os.clone()} onchange={move |on: bool| {
                        if !on && docker.get() == "rootful" {
                            docker.quiet("none".into());
                        }
                        standard.set(on);
                    }} />
                    <DockerField id="edit-user-docker" value={docker.get()} standard={standard.get()} host={props.host.clone()} onchange={move |value| docker.set(value)} />
                    <OutboundField id="edit-user-outbound" value={outbound.get()} os={props.host.os.clone()} open={docker.get() != "none" || standard.get()} onchange={move |value| outbound.set(value)} />
                }
                if busy.get() { { loading(if reviewing { waiting_text() } else { t("Checking…").into() }) } }
                <ErrorNotice error={error.get()} />
            </div>
        </Dialog>
    }
}

#[derive(Properties, PartialEq)]
pub struct ChangeUserProps {
    pub runner: LocalRunner,
    pub all: Vec<LocalRunner>,
    pub os: AttrValue,
    /// Whether it moved.
    pub onclose: Callback<bool>,
}

/// Moves a runner to another user: first which one, then what that changes.
#[component]
pub fn ChangeUser(props: &ChangeUserProps) -> Html {
    let runner = &props.runner;
    let request = &runner.record.request;
    let (name, unknown) = (runner.name().to_owned(), runner.job_unknown());
    let chosen = use_d::<UserChoice>();
    let plan = use_d::<Option<Vec<ReviewItem>>>(); // shown once the choice was checked
    let policy = use_s(|| if unknown { String::new() } else { "wait".into() });
    let waiting = use_waiting();
    let refused = use_d::<bool>(); // a job started after the list was read
    let busy = use_d::<bool>();
    let error = use_d::<String>();
    let steps = use_progress(&name);
    let own = suggested(&props.os, &name);
    let own = if own == request.user { String::new() } else { own };
    let user = {
        let UserChoice { existing, user } = chosen.get();
        if user.trim().is_empty() && !existing { own.clone() } else { user.trim().to_owned() }
    };
    let create = !chosen.get().existing;
    let risky = runner.job_at_risk() || refused.get();
    let reviewing = plan.get().is_some();
    let submit = {
        let (name, user, waiting, onclose) = (name.clone(), user.clone(), waiting.clone(), props.onclose.clone());
        move |()| {
            let (name, user, waiting, onclose) = (name.clone(), user.clone(), waiting.clone(), onclose.clone());
            error.quiet(String::new());
            busy.set(true);
            go(async move {
                if !reviewing {
                    match plan_runner_user(&name, &user, create).await {
                        Ok(items) => plan.quiet(Some(items)),
                        Err(failure) => error.quiet(failure),
                    }
                    return busy.set(false);
                }
                steps.quiet(Vec::new());
                let wait = if risky && policy.get() == "wait" { (*waiting.id).clone() } else { String::new() };
                match waiting.follow(change_runner_user(&name, &user, create, risky && policy.get() == "cancel", &wait)).await {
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
    let waits = waiting.on();
    let close = {
        let (waiting, onclose) = (waiting.clone(), props.onclose.clone());
        move |()| {
            waiting.stop();
            if waits || !busy.get() {
                onclose.emit(!steps.get().is_empty());
            }
        }
    };
    let back = {
        let close = close.clone();
        move |()| {
            if reviewing && !busy.get() {
                error.quiet(String::new());
                plan.set(None);
            } else {
                close(());
            }
        }
    };
    html! {
        <Dialog scrolling=true danger={reviewing && risky && policy.get() == "cancel"} heading={tr!("Change the user of {0}{1}", name, on_computer())} label={if reviewing { t("Step 2 of 2") } else { t("Step 1 of 2") }}
            primary={if reviewing { t("Move runner") } else { t("Next") }} secondary={if waits { t("Stop waiting") } else if reviewing { t("Back") } else { t("Cancel") }}
            disabled={busy.get() || user.is_empty() || (reviewing && risky && policy.get().is_empty())} onsecondary={Some(Callback::from(back))} onclose={close} onsubmit={submit}>
            <div class="stack">
                if let Some(plan) = plan.get() {
                    { plan_list(&plan, t("What this changes")) }
                    if risky {
                        { notice("warning", if unknown { t("The job state is unknown") } else { t("A job is running") }, t("Going ahead now cancels a running job, and GitHub marks it as cancelled.")) }
                        <JobChoice id="user-job" value={policy.get()} onchange={move |value| policy.set(value)} can_wait={!unknown} disabled={busy.get()} cancel={t("Cancel the running job and continue")} />
                    }
                    { step_list(&steps.get(), t("Progress")) }
                } else {
                    <p>{ t("It runs as ") }<strong>{ request.user.clone() }</strong>{ t(" now. Its registration, labels and settings stay; its work folder starts empty.") }</p>
                    <UserPicker id="change-user" legend={t("Run its jobs as")} first=true all={props.all.clone()} without={request.user.clone()} value={chosen.get()} policies={Policies::of(request)} placeholder={own} disabled={busy.get()}
                        onchange={move |value| { error.quiet(String::new()); chosen.set(value); }} />
                }
                if busy.get() { { loading(if waits { t("Waiting for the job to finish…").into() } else if reviewing { waiting_text() } else { t("Checking…").into() }) } }
                <ErrorNotice error={error.get()} />
            </div>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runner(name: &str, user: &str) -> LocalRunner {
        let mut runner = LocalRunner::default();
        runner.record.installed = true;
        runner.record.request = RunnerRequest { name: name.into(), user: user.into(), ..RunnerRequest::default() };
        runner.record.request.target.host = "github.com".into();
        runner
    }

    #[test]
    fn users_list_their_runners() {
        let mut all = vec![runner("web", "ghr-b"), runner("build-1", "ghr-a"), runner("build-2", "ghr-a"), runner("broken", "")];
        all[3].record.request.target = Target::default();
        all[2].record.user_created = true;
        let users = runner_users(&all);
        assert_eq!(users.iter().map(|user| (user.name.as_str(), user.runners.len(), user.created)).collect::<Vec<_>>(), [("ghr-a", 2, true), ("ghr-b", 1, false)]);
    }

    #[test]
    fn numbered_copies_are_one_entry() {
        let names = |list: &[&str]| grouped(&list.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>());
        assert_eq!(names(&["ci-10", "ci-9", "web", "ci-8", "ci-2"]), ["ci-2", "ci-8 to ci-10 (3)", "web"]);
        assert_eq!(names(&["ci-1", "ci-2", "ci-02"]), ["ci-1", "ci-2", "ci-02"]);
        assert!(names(&[]).is_empty());
    }

    #[test]
    fn only_a_matching_setup_shares_a_user() {
        let policies = |change: fn(&mut RunnerRequest)| {
            let mut request = RunnerRequest::default();
            change(&mut request);
            Policies::of(&request)
        };
        let plain = Policies::default();
        assert_eq!(plain.differs(&policies(|request| request.docker = Some(true))), "", "rootless Docker can differ");
        assert_eq!(plain.differs(&policies(|request| request.outbound = Some("web".into()))), "outbound limited to web ports");
        assert_eq!(policies(|request| request.profile = Some("standard".into())).differs(&plain), "the Restricted profile");
        assert_eq!((suggested("linux", "Build.Host_1"), suggested("linux", &"x".repeat(60)).len()), ("ghr-build-host-1".into(), 31));
        assert_eq!(suggested("windows", "Office.PC-backend-build-12"), "ghr-backend-build-12");
    }
}
