//! Adding a runner, or finishing one whose setup stopped.

use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::care::*;
use crate::overlay::*;
use crate::settings::label_list;
use crate::shared::*;
use crate::state::*;
use crate::users::*;

/// Another computer never asks: it needs root or sudo without a password.
pub fn waiting_text() -> String {
    if is_here() { t("Waiting for administrator authorization…").into() } else { tr!("Working on {0}…", here()) }
}

/// Two steps: where, then check and set up. The option pages open from the review and return to it.
#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    Target,
    Runner,
    User,
    Access,
    Review,
    Progress,
}

/// The labels every runner has; GitHub refuses them as extra ones. Matches BUILTIN_LABELS in core.
const BUILTIN_LABELS: [&str; 7] = ["self-hosted", "linux", "macos", "windows", "x64", "arm64", "arm"];

/// The label a new runner starts with: its own name, so a workflow can ask for exactly this runner.
fn own_label(name: &str) -> String {
    if BUILTIN_LABELS.contains(&name.to_lowercase().as_str()) { String::new() } else { name.into() }
}

const OPTIONS: [Page; 3] = [Page::Runner, Page::User, Page::Access];

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::Target => t("Where it runs jobs"),
            Page::Runner => t("Labels and startup"),
            Page::User => t("User and work folder"),
            Page::Access => t("Folders, Docker, network and limits"),
            Page::Review => t("Check and set up"),
            Page::Progress => t("Setting up"),
        }
    }
}

/// The choices as they are typed.
#[derive(Clone, Default, PartialEq)]
struct Form {
    url: String,
    name: String,
    labels: String,
    /// Until they are typed, the labels follow the name.
    labels_given: bool,
    group: String,
    ephemeral: bool,
    disable_update: bool,
    replace: bool,
    start_at_boot: bool,
    existing: bool,
    user: String,
    workspace: String,
    /// Once a folder is given, its field stays even when cleared, so it can't vanish mid-edit.
    folder_given: bool,
    folders: Vec<FolderGrant>,
    standard: bool,
    /// none, rootless or rootful.
    docker: String,
    outbound: String,
    jobs: JobSettings,
}

impl Form {
    fn of(initial: Option<&RunnerRequest>) -> Self {
        let Some(initial) = initial else { return Form { start_at_boot: true, docker: "none".into(), ..Form::default() } };
        Form {
            url: if initial.target.legacy() { String::new() } else { format!("https://github.com/{}", initial.target.name) },
            name: initial.name.clone(),
            labels: initial.labels().join(", "),
            labels_given: true,
            group: initial.group.clone().unwrap_or_default(),
            ephemeral: initial.ephemeral.unwrap_or_default(),
            disable_update: initial.disable_update.unwrap_or_default(),
            replace: false,
            start_at_boot: initial.start_at_boot,
            existing: !initial.create_user,
            user: initial.user.clone(),
            workspace: initial.workspace.clone().unwrap_or_default(),
            folder_given: initial.workspace.as_ref().is_some_and(|folder| !folder.is_empty()),
            folders: initial.folders.clone().unwrap_or_default(),
            standard: initial.profile.as_deref() == Some("standard"),
            docker: docker_of(initial).into(),
            outbound: initial.outbound.clone().unwrap_or_default(),
            jobs: JobSettings::of(initial),
        }
    }

    fn request(&self, info: &TargetInfo, name: &str, jit: bool) -> RunnerRequest {
        let user = self.user.trim();
        let mut request = RunnerRequest {
            target: info.target.clone(),
            name: name.into(),
            labels: Some(label_list(&self.labels)),
            group: Some(if info.target.scope == "repo" { String::new() } else { self.group.trim().into() }),
            ephemeral: Some(!jit && self.ephemeral),
            jit: Some(jit),
            disable_update: Some(self.disable_update),
            replace: (!jit && self.replace).then_some(true),
            user: if user.is_empty() && !self.existing { info.default_user.clone() } else { user.into() },
            create_user: !self.existing,
            workspace: Some(self.workspace.trim().into()),
            folders: Some(self.folders.iter().filter(|folder| !folder.path.trim().is_empty()).cloned().collect()),
            start_at_boot: !jit && self.start_at_boot,
            profile: Some(if self.standard { "standard" } else { "restricted" }.into()),
            docker: Some(self.docker != "none"),
            docker_rootful: Some(self.docker == "rootful"),
            outbound: Some(self.outbound.clone()),
            ..RunnerRequest::default()
        };
        self.jobs.put_in(&mut request);
        request
    }
}

#[derive(Properties, PartialEq)]
pub struct AddRunnerProps {
    pub profiles: Vec<Account>,
    #[prop_or_default]
    pub active: AttrValue,
    /// Starts with pasting a token.
    #[prop_or_default]
    pub token: bool,
    /// Resumes an unfinished setup with its saved settings; a retry needs the same settings.
    #[prop_or_default]
    pub initial: Option<RunnerRequest>,
    /// The runners already here, to show who runs what.
    pub all: Vec<LocalRunner>,
    /// Whether something changed.
    pub onclose: Callback<bool>,
}

fn token_kinds() -> Html {
    html! {
        <ul class="plain-list">
            <li><strong>{ t("Registration token") }</strong>{ t(": lets one runner join this repository or organization for one hour. It can’t read code or change settings. Copy it from the runner settings page on GitHub.") }</li>
            <li><strong>{ t("Removal token") }</strong>{ t(": only removes runners from the same place, also for one hour.") }</li>
            <li><strong>{ t("Saved account") }</strong>{ t(": requests those tokens for you and can also change labels, groups and remove runners on GitHub. It needs administrator-level runner permission.") }</li>
        </ul>
    }
}

/// The account to use: the chosen one, or while accounts still arrive the default.
fn account_of(profiles: &[Account], chosen: &str) -> String {
    let account = profiles.iter().find(|item| item.id == chosen).or_else(|| profiles.iter().find(|item| item.default)).or(profiles.first());
    account.map(|account| account.id.clone()).unwrap_or_default()
}

#[component]
pub fn AddRunner(props: &AddRunnerProps) -> Html {
    let page = use_d::<Page>();
    let defaults = use_d::<Option<RunnerDefaults>>();
    let by_token = use_s(|| props.token || props.profiles.is_empty());
    let chosen = use_s(|| props.active.to_string());
    let form = use_s(|| Form::of(props.initial.as_ref()));
    let before = use_d::<Form>(); // what an option page started with; Back returns to it
    let info = use_d::<Option<TargetInfo>>();
    let checked = use_d::<usize>(); // how often; the same target again reads its groups again
    let choices = use_d::<Vec<Resource>>();
    let discovering = use_d::<bool>();
    let groups = use_d::<Option<Vec<String>>>();
    let plan = use_d::<Option<RunnerPlan>>();
    let token = use_d::<String>();
    let error = use_d::<String>();
    let working = use_d::<bool>();
    let result = use_d::<&'static str>(); // done, failed or cancelled once setup ended
    let stop = use_d::<Stop>();
    let jit = props.initial.as_ref().is_some_and(RunnerRequest::is_jit); // set up with the ghrunner command; finishing its setup keeps the choice

    let now = form.get();
    let host = defaults.get().unwrap_or_default();
    let name = if now.name.trim().is_empty() { host.name.clone() } else { now.name.trim().to_owned() };
    let steps = use_progress(&name);
    let offline = by_token.get();
    let account = if offline { String::new() } else { account_of(&props.profiles, &chosen.get()) };

    use_effect_with((), move |()| {
        go(async move {
            match runner_defaults().await {
                Ok(read) => defaults.set(Some(read)),
                Err(failure) => error.set(failure),
            }
        });
    });
    use_live(account.clone(), move |account, live| {
        if account.is_empty() {
            return;
        }
        discovering.set(true);
        let (repositories, organizations) = (inventory(account, "repositories", "", ""), inventory(account, "organizations", "", ""));
        go(async move {
            let read = futures_util::future::join(repositories.into_future(), organizations.into_future()).await;
            if !live.on() {
                return;
            }
            discovering.quiet(false);
            choices.set(match read {
                (Ok(repositories), Ok(organizations)) => {
                    let organizations = organizations.into_iter().filter(|item| !item.login.is_empty()).map(|item| Resource { name: item.login, private: None });
                    let repositories = repositories.into_iter().filter(|item| !item.full_name.is_empty()).map(|item| Resource { name: item.full_name, private: Some(item.private) });
                    organizations.chain(repositories).collect()
                }
                _ => Vec::new(),
            });
        });
    });
    use_live((account.clone(), info.get(), checked.get()), move |(account, info, _), live| {
        let Some(target) = info.as_ref().map(|info| &info.target).filter(|target| !account.is_empty() && target.scope != "repo") else { return groups.set(None) };
        let asked = crate::calls::groups(account, &target.scope, &target.name);
        go(async move {
            let read = asked.await;
            if live.on() {
                groups.set(read.ok().map(|items| items.into_iter().filter_map(|item| item.name.filter(|name| !name.is_empty())).collect()));
            }
        });
    });
    // Changing the page or checking again removes the button that was pressed; without this, focus would leave the dialog.
    use_effect_with((page.get(), working.get()), |_| {
        if document().active_element().is_some_and(|element| element.tag_name() != "BODY") {
            return;
        }
        focus_first(&[
            ".cds--modal.is-visible .cds--modal-container [data-modal-primary-focus]",
            ".cds--modal.is-visible .cds--modal-footer .cds--btn:last-child:not(:disabled)",
            ".cds--modal.is-visible .cds--modal-container",
        ]);
    });

    let next = {
        let (account, name) = (account.clone(), name.clone());
        move || {
            let (account, name, now) = (account.clone(), name.clone(), form.get());
            error.set(String::new());
            go(async move {
                let work = async {
                    if page.get() == Page::Target {
                        let parsed = parse_runner_target(&now.url, &name).await?;
                        if info.get().is_some_and(|info| info.url != parsed.url) {
                            form.change(|form| form.group.clear()); // groups belong to one organization
                        }
                        if !now.labels_given {
                            form.change(|form| form.labels = own_label(&name));
                        }
                        checked.quiet(checked.get() + 1);
                        info.set(Some(parsed));
                    }
                    let Some(info) = info.get() else { return Ok(()) };
                    plan.quiet(None);
                    // Shown even when the check fails: one of the options may be the cause.
                    page.quiet(Page::Review);
                    working.set(true);
                    plan.set(Some(preview_runner(&form.get().request(&info, &name, jit), &account).await?));
                    Ok(())
                };
                let answer: Answer<()> = work.await;
                working.quiet(false);
                error.set(answer.err().unwrap_or_default());
            });
        }
    };
    let apply = {
        let (account, name) = (account.clone(), name.clone());
        move || {
            let Some(info) = info.get().filter(|_| !working.get()) else { return };
            let secret = if offline { token.get() } else { String::new() }; // an account requests its own token
            token.quiet(String::new());
            steps.quiet(Vec::new());
            result.quiet("");
            error.quiet(String::new());
            working.quiet(true);
            page.set(Page::Progress);
            let pending = add_runner(&form.get().request(&info, &name, jit), &account, &secret);
            stop.quiet(pending.stop.clone());
            go(async move {
                let answer = pending.await;
                stop.quiet(Stop::default());
                working.quiet(false);
                result.quiet(match &answer {
                    Ok(_) => "done",
                    Err(failure) if failure.to_lowercase().contains("cancel") => "cancelled",
                    Err(_) => "failed",
                });
                error.set(answer.err().unwrap_or_default());
            });
        }
    };

    let (shown, busy, ended) = (page.get(), working.get(), result.get());
    let option = OPTIONS.contains(&shown);
    let registered = steps.get().iter().any(|step| step.name == "register" && step.status == "done");
    let needs_token = offline && !registered && !jit;
    // A JIT runner registers through an account for every job, so it can't continue with a pasted token.
    let ready = match shown {
        Page::Target => !now.url.trim().is_empty() && if offline { !jit } else { !account.is_empty() },
        Page::Review => plan.get().is_some_and(|plan| plan.supported) && (!needs_token || !token.get().trim().is_empty()),
        Page::Access => now.jobs.valid(),
        _ => true,
    };
    let primary = match shown {
        Page::Review => t("Set up runner"),
        Page::Progress if busy => t("Stop after this step"),
        Page::Progress if ended == "done" => t("Done"),
        Page::Progress => t("Retry"),
        _ if option => t("Save options"),
        _ => t("Next"),
    };
    let secondary = match shown {
        Page::Progress if !busy => t("Close"),
        Page::Progress => "",
        Page::Target => t("Cancel"),
        _ => t("Back"),
    };
    let submit = {
        let (next, onclose) = (next.clone(), props.onclose.clone());
        move |()| match shown {
            Page::Progress if busy => stop.get().stop(),
            Page::Progress if ended == "done" => onclose.emit(true),
            Page::Progress => page.set(Page::Review),
            Page::Review => apply(),
            _ => next(),
        }
    };
    let back = {
        let onclose = props.onclose.clone();
        move |()| match shown {
            Page::Progress if busy => {}
            Page::Progress => onclose.emit(ended == "done" || !steps.get().is_empty()),
            Page::Review => {
                error.quiet(String::new());
                page.set(Page::Target);
            }
            _ if option => {
                error.quiet(String::new());
                form.quiet(before.get());
                page.set(Page::Review);
            }
            _ => onclose.emit(false),
        }
    };
    let close = {
        let onclose = props.onclose.clone();
        move |()| if !busy { onclose.emit(shown == Page::Progress && !steps.get().is_empty()) }
    };
    let label = match shown {
        Page::Progress => name.clone(),
        _ if option => t("Options").into(),
        Page::Target => t("Step 1 of 2").into(),
        _ => t("Step 2 of 2").into(),
    };
    let typed = |change: fn(&mut Form, String)| move |text: String| form.change(|form| change(form, text));
    let ticked = |change: fn(&mut Form, bool)| move |on: bool| form.change(|form| change(form, on));

    let target = || {
        let picked = choices.get().iter().find(|item| now.url == format!("https://github.com/{}", item.name)).map(|item| item.name.clone());
        let mut credentials = vec![("credential-account".into(), choice("account", t("Use a saved account"))), ("credential-token".into(), choice("token", t("Paste a registration token from GitHub (no account needed)")))];
        credentials[0].1.disabled = props.profiles.is_empty();
        html! {
            <>
                <RadioGroup legend={t("Credential")} name="credential" value={if offline { "token" } else { "account" }} items={credentials} first={!offline} onchange={move |value: String| by_token.set(value == "token")} />
                if jit && offline { { notice("info", t("This is a just-in-time runner"), t("It registers through a saved account for every job. Connect or choose an account to continue.")) } }
                if !offline {
                    <Select id="runner-account" label={t("Account")} value={account.clone()} onchange={move |value| chosen.set(value)}
                        items={props.profiles.iter().map(|item| choice(item.id.clone(), item.label() + if item.default { " · default" } else { "" })).collect::<Vec<_>>()} />
                    <ResourcePicker id="runner-target-picker" label={t("Choose a repository or organization")} kind={t("repositories and organizations")} resources={choices.get()} loading={discovering.get()} value={picked.unwrap_or_default()}
                        onchange={typed(|form, value| form.url = if value.is_empty() { value } else { format!("https://github.com/{value}") })} />
                }
                <TextInput id="runner-url" label={t("Repository or organization URL")} value={now.url.clone()} placeholder="https://github.com/OWNER/REPO" first={offline}
                    helper={t("Or enter it here: https://github.com/OWNER/REPO for a repository, https://github.com/ORG for an organization.")} onchange={typed(|form, text| form.url = text)} />
                <TextInput id="runner-name" label={t("Runner name")} value={now.name.clone()} placeholder={host.name.clone()} helper={t("Letters, digits, dot, dash or underscore. GitHub shows this name.")} onchange={typed(|form, text| form.name = text)} />
                if !offline { <p class="helper">{ t("The account needs administrator access to the target: Administration (write) on a repository, or Self-hosted runners (write) on an organization.") }</p> }
                { token_kinds() }
            </>
        }
    };
    let runner = |info: &TargetInfo| html! {
        <>
            <TextInput id="runner-labels" first=true label={t("Extra labels (optional)")} value={now.labels.clone()} placeholder="gpu, build"
                helper={t("Comma separated. Starts with the runner’s name, so a workflow can ask for exactly this runner. The built-in labels self-hosted, operating system and architecture are always kept.")}
                onchange={typed(|form, text| {
                    form.labels = text;
                    form.labels_given = true;
                })} />
            if info.target.scope != "repo" {
                if let Some(groups) = groups.get() {
                    <Select id="runner-group" label={t("Runner group")} value={now.group.clone()} onchange={typed(|form, text| form.group = text)}
                        items={[choice("", t("Default group"))].into_iter().chain(groups.iter().map(|group| choice(group.clone(), group.clone()))).collect::<Vec<_>>()} />
                } else {
                    <TextInput id="runner-group" label={t("Runner group (optional)")} value={now.group.clone()} helper={t("Leave empty for the default group.")} onchange={typed(|form, text| form.group = text)} />
                }
            }
            <fieldset class="stack-tight">
                <legend class="cds--label">{ t("Behavior") }</legend>
                <Checkbox id="runner-boot" label={t("Start when the computer starts")} checked={!jit && now.start_at_boot} disabled={jit} onchange={ticked(|form, on| form.start_at_boot = on)} />
                <Checkbox id="runner-ephemeral" label={t("Ephemeral: take one job, then unregister")} checked={!jit && now.ephemeral} disabled={jit} onchange={ticked(|form, on| form.ephemeral = on)} />
                <Checkbox id="runner-update" label={t("Turn off the runner’s automatic updates")} checked={now.disable_update} onchange={ticked(|form, on| form.disable_update = on)}
                    helper={if now.disable_update { t("GitHub only sends jobs to runners within its supported versions; use Change runner version in the runner’s Settings to update it.") } else { "" }} />
                <Checkbox id="runner-replace" label={t("Replace a runner that already has this name on GitHub")} checked={!jit && now.replace} disabled={jit} onchange={ticked(|form, on| form.replace = on)}
                    helper={t("For a runner whose computer is gone. Without this, setup stops if GitHub already lists the name.")} />
            </fieldset>
        </>
    };
    let user = |info: &TargetInfo| {
        let folder = format!("{}/work/{name}", host.base);
        html! {
            <>
                <ProfileField id="runner-profile" standard={now.standard} os={host.os.clone()} onchange={move |on: bool| form.change(|form| {
                    form.standard = on;
                    if !on && form.docker == "rootful" {
                        form.docker = "none".into();
                    }
                })} />
                <UserPicker id="runner-user" legend={t("Run jobs as")} all={props.all.clone()} value={UserChoice { existing: now.existing, user: now.user.clone() }} placeholder={info.default_user.clone()}
                    policies={Policies { standard: now.standard, outbound: now.outbound.clone(), rootful: now.docker == "rootful" }}
                    onchange={move |UserChoice { existing, user }| form.change(|form| (form.existing, form.user) = (existing, user))} />
                if !now.existing && !now.standard && !now.folder_given {
                    <p class="helper" id="runner-workspace-default">{ tr!("Work folder: {0} (the default for a new dedicated user with the Restricted profile; choose Standard or an existing user to pick another).", folder) }</p>
                } else {
                    <FolderInput id="runner-workspace" label={t("Work folder (optional)")} value={now.workspace.clone()} placeholder={folder} helper={t("Any folder outside home folders and system locations, including another drive. It becomes private to the runner user.")}
                        onchange={typed(|form, text| {
                            form.workspace = text;
                            form.folder_given = true;
                        })} />
                }
            </>
        }
    };
    let access = || {
        let folder = |(index, folder): (usize, &FolderGrant)| {
            let edit = move |change: fn(&mut FolderGrant, String)| move |text: String| form.change(|form| change(&mut form.folders[index], text));
            html! {
                <div class="form-row" key={index}>
                    <div class="field"><FolderInput id={format!("folder-{index}")} label={tr!("Folder {0}", index + 1)} value={folder.path.clone()} placeholder="/srv/data" onchange={edit(|folder, text| folder.path = text)} /></div>
                    <div class="field field--narrow"><Select id={format!("folder-access-{index}")} label={t("Access")} value={folder.access.clone()} items={vec![choice("read", t("Read only")), choice("write", t("Read and write"))]} onchange={edit(|folder, text| folder.access = text)} /></div>
                    <Button kind="ghost" size="md" onclick={move |_| form.change(|form| drop(form.folders.remove(index)))}>{ tr!("Remove folder {0}", index + 1) }</Button>
                </div>
            }
        };
        html! {
            <>
                <fieldset class="stack-tight">
                    <legend class="cds--label">{ t("Extra folders the runner can use") }</legend>
                    <>{ for now.folders.iter().enumerate().map(folder) }</>
                    <div><Button kind="tertiary" size="sm" icon={&ADD} onclick={move |_| form.change(|form| form.folders.push(FolderGrant { path: String::new(), access: "read".into() }))}>{ t("Add folder") }</Button></div>
                    <p class="description">{ t("Links are resolved first. Your home folder itself, credential folders such as .ssh and .config, system folders and other people’s files can’t be granted. Parent folders get pass-through access only.") }</p>
                </fieldset>
                <DockerField id="runner-docker" value={now.docker.clone()} standard={now.standard} host={host.clone()} onchange={typed(|form, value| form.docker = value)} />
                <OutboundField id="runner-outbound" value={now.outbound.clone()} os={host.os.clone()} open={now.docker != "none" || now.standard} onchange={typed(|form, value| form.outbound = value)} />
                <JobSettingsFields id="runner" value={now.jobs.clone()} os={host.os.clone()} onchange={move |jobs| form.change(|form| form.jobs = jobs)} />
            </>
        }
    };
    let review = |info: &TargetInfo| {
        let page_url = info.settings_url.clone();
        let again = next.clone();
        let plan = plan.get();
        html! {
            <>
                <p>{ t("This is what setup will do. The recommended settings are filled in; change them only if your jobs need it.") }</p>
                <div class="toolbar" role="group" aria-label={t("Options")}>
                    { for OPTIONS.iter().map(|option| html! { <Button key={option.title()} size="sm" kind="tertiary" disabled={busy} onclick={move |_| { error.quiet(String::new()); before.quiet(form.get()); page.set(*option); }}>{ option.title() }{ "…" }</Button> }) }
                    if plan.is_none() && !busy { <Button size="sm" onclick={move |_| again()}>{ t("Check again") }</Button> }
                </div>
                if let Some(plan) = plan {
                    if !plan.supported { { notice("error", tr!("Not supported on {0}", here()), plan.reason.clone()) } }
                    { plan_list(&plan.review, "") }
                    if needs_token {
                        <p>{ t("Open ") }<button type="button" class="link-button" onclick={move |_| open(&page_url)}>{ info.settings_url.clone() }</button>{ t(", choose your operating system and copy the value after ") }<code>{ "--token" }</code>{ t(". It works for one hour and is never saved.") }</p>
                        <PasswordInput id="runner-token" label={t("Registration token")} value={token.get()} onchange={move |value| token.set(value)} first=true />
                    }
                    <p class="description">{ if is_here() { t("Your computer asks for administrator authorization to make these changes.").to_owned() } else { tr!("These changes are made on {0} over SSH, as root or with sudo.", here()) } }</p>
                }
            </>
        }
    };
    let progress = || html! {
        <>
            if steps.get().is_empty() && busy { { loading(waiting_text()) } }
            { step_list(&steps.get(), t("Setup progress")) }
            if ended == "done" {
                <p role="status" class="feedback">{ if jit { t("The runner is set up. Serve jobs with ghrunner runner jit.") } else { t("The runner is set up and connected to GitHub. To run several jobs at the same time, open it and choose Settings.") } }</p>
            } else if !ended.is_empty() {
                <p>{ tr!("{0} Steps already done are kept. Choose Retry to continue from where it stopped{1}, or remove the runner to undo them.", if ended == "cancelled" { t("Setup stopped.") } else { t("Setup stopped at the failed step.") }, if needs_token { t(" (you’ll need a fresh registration token)") } else { "" }) }</p>
            }
        </>
    };
    let content = match (shown, info.get()) {
        (Page::Target, _) => target(),
        (Page::Progress, _) => progress(),
        (Page::Runner, Some(info)) => runner(&info),
        (Page::User, Some(info)) => user(&info),
        (Page::Access, Some(_)) => access(),
        (Page::Review, Some(info)) => review(&info),
        _ => Html::default(),
    };
    html! {
        <Dialog scrolling=true heading={tr!("Add runner · {0}", shown.title())} {label} {primary} {secondary} disabled={(busy && shown != Page::Progress) || !ready}
            onsecondary={Some(Callback::from(back))} onclose={close} onsubmit={submit}>
            <div class="stack">
                if defaults.get().is_some_and(|defaults| !defaults.supported) { { notice("warning", tr!("Not available on {0}", here()), host.reason.clone()) } }
                { content }
                if busy && shown != Page::Progress { { loading(t("Checking…")) } }
                <ErrorNotice error={error.get()} title={if shown == Page::Progress { t("Setup didn’t finish") } else { t("Check this step") }} />
            </div>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_request_comes_back_unchanged() {
        let info = TargetInfo { target: Target { host: "github.com".into(), scope: "org".into(), name: "o".into() }, default_user: "ghr-a".into(), ..Default::default() };
        let mut form = Form::of(None);
        form.labels = " gpu,, build ".into();
        form.group = "team ".into();
        form.docker = "rootless".into();
        let request = form.request(&info, "a", false);
        assert_eq!((request.user.as_str(), request.create_user, request.start_at_boot), ("ghr-a", true, true));
        assert_eq!(request.labels(), ["gpu", "build"]);
        assert_eq!(Form::of(Some(&request)).request(&info, "a", false), request);
        assert!(form.request(&info, "a", true).ephemeral == Some(false) && !form.request(&info, "a", true).start_at_boot);
    }

    #[test]
    fn a_name_is_a_label_unless_it_is_built_in() {
        assert_eq!((own_label("build-1").as_str(), own_label("Linux").as_str()), ("build-1", ""));
    }

    #[test]
    fn the_default_account_is_used_until_one_is_chosen() {
        let account = |id: &str, default| Account { id: id.into(), default, ..Default::default() };
        let all = [account("a", false), account("b", true)];
        assert_eq!(account_of(&all, "a"), "a");
        assert_eq!(account_of(&all, "gone"), "b");
        assert_eq!(account_of(&all[..1], ""), "a");
        assert_eq!(account_of(&[], ""), "");
    }
}
