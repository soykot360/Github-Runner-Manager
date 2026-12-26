//! Adding a runner, or finishing one whose setup stopped.

use yew::prelude::*;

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
    if is_here() { "Waiting for administrator authorization…".into() } else { format!("Working on {}…", here()) }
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
            Page::Target => "Where it runs jobs",
            Page::Runner => "Labels and startup",
            Page::User => "User and work folder",
            Page::Access => "Folders, Docker, network and limits",
            Page::Review => "Check and set up",
            Page::Progress => "Setting up",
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
    outbound: bool,
    jobs: JobSettings,
}

impl Form {
    fn of(initial: Option<&RunnerRequest>) -> Self {
        let Some(initial) = initial else { return Form { start_at_boot: true, docker: "none".into(), ..Form::default() } };
        let docker = match (initial.docker == Some(true), initial.docker_rootful == Some(true)) {
            (false, _) => "none",
            (true, false) => "rootless",
            (true, true) => "rootful",
        };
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
            docker: docker.into(),
            outbound: initial.outbound.as_deref() == Some("web"),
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
            outbound: Some(if self.outbound { "web" } else { "" }.into()),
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
            <li><strong>{ "Registration token" }</strong>{ ": lets one runner join this repository or organization for one hour. It can’t read code or change settings. Copy it from the runner settings page on GitHub." }</li>
            <li><strong>{ "Removal token" }</strong>{ ": only removes runners from the same place, also for one hour." }</li>
            <li><strong>{ "Saved account" }</strong>{ ": requests those tokens for you and can also change labels, groups and remove runners on GitHub. It needs administrator-level runner permission." }</li>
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
        Page::Review => "Set up runner",
        Page::Progress if busy => "Stop after this step",
        Page::Progress if ended == "done" => "Done",
        Page::Progress => "Retry",
        _ if option => "Save options",
        _ => "Next",
    };
    let secondary = match shown {
        Page::Progress if !busy => "Close",
        Page::Progress => "",
        Page::Target => "Cancel",
        _ => "Back",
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
        _ if option => "Options".into(),
        Page::Target => "Step 1 of 2".into(),
        _ => "Step 2 of 2".into(),
    };
    let typed = |change: fn(&mut Form, String)| move |text: String| form.change(|form| change(form, text));
    let ticked = |change: fn(&mut Form, bool)| move |on: bool| form.change(|form| change(form, on));

    let target = || {
        let picked = choices.get().iter().find(|item| now.url == format!("https://github.com/{}", item.name)).map(|item| item.name.clone());
        let mut credentials = vec![("credential-account".into(), choice("account", "Use a saved account")), ("credential-token".into(), choice("token", "Paste a registration token from GitHub (no account needed)"))];
        credentials[0].1.disabled = props.profiles.is_empty();
        html! {
            <>
                <RadioGroup legend="Credential" name="credential" value={if offline { "token" } else { "account" }} items={credentials} first={!offline} onchange={move |value: String| by_token.set(value == "token")} />
                if jit && offline { { notice("info", "This is a just-in-time runner", "It registers through a saved account for every job. Connect or choose an account to continue.") } }
                if !offline {
                    <Select id="runner-account" label="Account" value={account.clone()} onchange={move |value| chosen.set(value)}
                        items={props.profiles.iter().map(|item| choice(item.id.clone(), item.label() + if item.default { " · default" } else { "" })).collect::<Vec<_>>()} />
                    <ResourcePicker id="runner-target-picker" label="Choose a repository or organization" kind="repositories and organizations" resources={choices.get()} loading={discovering.get()} value={picked.unwrap_or_default()}
                        onchange={typed(|form, value| form.url = if value.is_empty() { value } else { format!("https://github.com/{value}") })} />
                }
                <TextInput id="runner-url" label="Repository or organization URL" value={now.url.clone()} placeholder="https://github.com/OWNER/REPO" first={offline}
                    helper="Or enter it here: https://github.com/OWNER/REPO for a repository, https://github.com/ORG for an organization." onchange={typed(|form, text| form.url = text)} />
                <TextInput id="runner-name" label="Runner name" value={now.name.clone()} placeholder={host.name.clone()} helper="Letters, digits, dot, dash or underscore. GitHub shows this name." onchange={typed(|form, text| form.name = text)} />
                if !offline { <p class="helper">{ "The account needs administrator access to the target: Administration (write) on a repository, or Self-hosted runners (write) on an organization." }</p> }
                { token_kinds() }
            </>
        }
    };
    let runner = |info: &TargetInfo| html! {
        <>
            <TextInput id="runner-labels" first=true label="Extra labels (optional)" value={now.labels.clone()} placeholder="gpu, build"
                helper="Comma separated. Starts with the runner’s name, so a workflow can ask for exactly this runner. The built-in labels self-hosted, operating system and architecture are always kept."
                onchange={typed(|form, text| {
                    form.labels = text;
                    form.labels_given = true;
                })} />
            if info.target.scope != "repo" {
                if let Some(groups) = groups.get() {
                    <Select id="runner-group" label="Runner group" value={now.group.clone()} onchange={typed(|form, text| form.group = text)}
                        items={[choice("", "Default group")].into_iter().chain(groups.iter().map(|group| choice(group.clone(), group.clone()))).collect::<Vec<_>>()} />
                } else {
                    <TextInput id="runner-group" label="Runner group (optional)" value={now.group.clone()} helper="Leave empty for the default group." onchange={typed(|form, text| form.group = text)} />
                }
            }
            <fieldset class="stack-tight">
                <legend class="cds--label">{ "Behavior" }</legend>
                <Checkbox id="runner-boot" label="Start when the computer starts" checked={!jit && now.start_at_boot} disabled={jit} onchange={ticked(|form, on| form.start_at_boot = on)} />
                <Checkbox id="runner-ephemeral" label="Ephemeral: take one job, then unregister" checked={!jit && now.ephemeral} disabled={jit} onchange={ticked(|form, on| form.ephemeral = on)} />
                <Checkbox id="runner-update" label="Turn off the runner’s automatic updates" checked={now.disable_update} onchange={ticked(|form, on| form.disable_update = on)}
                    helper={if now.disable_update { "GitHub only sends jobs to runners within its supported versions; use Change runner version in the runner’s Settings to update it." } else { "" }} />
                <Checkbox id="runner-replace" label="Replace a runner that already has this name on GitHub" checked={!jit && now.replace} disabled={jit} onchange={ticked(|form, on| form.replace = on)}
                    helper="For a runner whose computer is gone. Without this, setup stops if GitHub already lists the name." />
            </fieldset>
        </>
    };
    let user = |info: &TargetInfo| {
        let folder = format!("{}/work/{name}", host.base);
        html! {
            <>
                <RadioGroup legend="Profile" name="runner-profile" value={if now.standard { "standard" } else { "restricted" }}
                    items={vec![("runner-profile-restricted".into(), choice("restricted", "Restricted service user (recommended): no login, SSH, SFTP or sudo; sandboxed service; rootless Docker only")),
                        ("runner-profile-standard".into(), choice("standard", "Standard: no SSH denial or service sandbox; allows rootful Docker"))]}
                    onchange={typed(|form, value| {
                        form.standard = value == "standard";
                        if !form.standard && form.docker == "rootful" {
                            form.docker = "none".into();
                        }
                    })} />
                <p class="helper">{ if now.standard { "Inbound logins as the runner user follow the computer’s normal rules." } else {
                    "Inbound: the runner user can’t sign in, and SSH and SFTP logins as it are refused. This is separate from the optional outbound port limit under Folders, Docker, network and limits." } }
                    if host.os == "darwin" { { " On macOS the service runs as the user without a separate sandbox." } }</p>
                <UserPicker id="runner-user" legend="Run jobs as" all={props.all.clone()} value={UserChoice { existing: now.existing, user: now.user.clone() }} placeholder={info.default_user.clone()}
                    policies={Policies { standard: now.standard, web: now.outbound, rootful: now.docker == "rootful" }}
                    onchange={move |UserChoice { existing, user }| form.change(|form| (form.existing, form.user) = (existing, user))} />
                if !now.existing && !now.standard && !now.folder_given {
                    <p class="helper" id="runner-workspace-default">{ format!("Work folder: {folder} (the default for a new dedicated user with the Restricted profile; choose Standard or an existing user to pick another).") }</p>
                } else {
                    <TextInput id="runner-workspace" label="Work folder (optional)" value={now.workspace.clone()} placeholder={folder} helper="Any folder outside home folders and system locations, including another drive. It becomes private to the runner user."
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
                    <div class="field"><TextInput id={format!("folder-{index}")} label={format!("Folder {}", index + 1)} value={folder.path.clone()} placeholder="/srv/data" onchange={edit(|folder, text| folder.path = text)} /></div>
                    <div class="field field--narrow"><Select id={format!("folder-access-{index}")} label="Access" value={folder.access.clone()} items={vec![choice("read", "Read only"), choice("write", "Read and write")]} onchange={edit(|folder, text| folder.access = text)} /></div>
                    <Button kind="ghost" size="md" onclick={move |_| form.change(|form| drop(form.folders.remove(index)))}>{ format!("Remove folder {}", index + 1) }</Button>
                </div>
            }
        };
        let mut docker = vec![choice("none", "No Docker"), choice("rootless", "Rootless Docker"), choice("rootful", "Rootful Docker (docker group)")];
        docker[1].disabled = host.os != "linux";
        docker[2].disabled = !now.standard || !host.docker.supported;
        let about = match now.docker.as_str() {
            "rootless" => "Docker’s own daemon running as the runner user. Containers can’t gain root on the computer; they run outside the service sandbox.",
            "rootful" => &host.docker.grant,
            _ if host.docker.rootless => "Off by default.",
            _ => &host.docker.rootless_reason,
        };
        let mac = host.os == "darwin";
        html! {
            <>
                <fieldset class="stack-tight">
                    <legend class="cds--label">{ "Extra folders the runner can use" }</legend>
                    <>{ for now.folders.iter().enumerate().map(folder) }</>
                    <div><Button kind="tertiary" size="sm" icon={&ADD} onclick={move |_| form.change(|form| form.folders.push(FolderGrant { path: String::new(), access: "read".into() }))}>{ "Add folder" }</Button></div>
                    <p class="description">{ "Links are resolved first. Your home folder itself, credential folders such as .ssh and .config, system folders and other people’s files can’t be granted. Parent folders get pass-through access only." }</p>
                </fieldset>
                <Select id="runner-docker" label="Docker for jobs" value={now.docker.clone()} items={docker} helper={about.to_owned()} onchange={typed(|form, value| form.docker = value)} />
                if now.docker == "rootful" { { notice("warning", "Administrator-equivalent access", "Jobs that can use the root Docker socket can control the computer. This is outside the restricted profile; only use it for trusted workflows.") } }
                <fieldset class="stack-tight">
                    <legend class="cds--label">{ "Outbound network" }</legend>
                    <Checkbox id="runner-outbound" label="Only allow DNS, HTTP and HTTPS ports out (any host)" checked={now.outbound} disabled={mac} onchange={ticked(|form, on| form.outbound = on)}
                        helper={if mac { "Not available on macOS: it has no per-user firewall rule." } else {
                            "A port filter for connections the runner user opens: SSH and every other port are blocked. Destinations aren’t filtered, so any host on ports 53, 80 and 443 stays reachable." }} />
                </fieldset>
                <JobSettingsFields id="runner" value={now.jobs.clone()} linux={host.os == "linux"} onchange={move |jobs| form.change(|form| form.jobs = jobs)} />
            </>
        }
    };
    let review = |info: &TargetInfo| {
        let page_url = info.settings_url.clone();
        let again = next.clone();
        let plan = plan.get();
        html! {
            <>
                <p>{ "This is what setup will do. The recommended settings are filled in; change them only if your jobs need it." }</p>
                <div class="toolbar" role="group" aria-label="Options">
                    { for OPTIONS.iter().map(|option| html! { <Button key={option.title()} size="sm" kind="tertiary" disabled={busy} onclick={move |_| { error.quiet(String::new()); before.quiet(form.get()); page.set(*option); }}>{ option.title() }{ "…" }</Button> }) }
                    if plan.is_none() && !busy { <Button size="sm" onclick={move |_| again()}>{ "Check again" }</Button> }
                </div>
                if let Some(plan) = plan {
                    if !plan.supported { { notice("error", format!("Not supported on {}", here()), plan.reason.clone()) } }
                    { plan_list(&plan.review, "") }
                    if needs_token {
                        <p>{ "Open " }<button type="button" class="link-button" onclick={move |_| open(&page_url)}>{ info.settings_url.clone() }</button>{ ", choose your operating system and copy the value after " }<code>{ "--token" }</code>{ ". It works for one hour and is never saved." }</p>
                        <PasswordInput id="runner-token" label="Registration token" value={token.get()} onchange={move |value| token.set(value)} first=true />
                    }
                    <p class="description">{ if is_here() { "Your computer asks for administrator authorization to make these changes.".to_owned() } else { format!("These changes are made on {} over SSH, as root or with sudo.", here()) } }</p>
                }
            </>
        }
    };
    let progress = || html! {
        <>
            if steps.get().is_empty() && busy { { loading(waiting_text()) } }
            { step_list(&steps.get(), "Setup progress") }
            if ended == "done" {
                <p role="status" class="feedback">{ if jit { "The runner is set up. Serve jobs with ghrunner runner jit." } else { "The runner is set up and connected to GitHub. To run several jobs at the same time, open it and choose Settings." } }</p>
            } else if !ended.is_empty() {
                <p>{ format!("{} Steps already done are kept. Choose Retry to continue from where it stopped{}, or remove the runner to undo them.",
                    if ended == "cancelled" { "Setup stopped." } else { "Setup stopped at the failed step." }, if needs_token { " (you’ll need a fresh registration token)" } else { "" }) }</p>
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
        <Dialog scrolling=true heading={format!("Add runner · {}", shown.title())} {label} {primary} {secondary} disabled={(busy && shown != Page::Progress) || !ready}
            onsecondary={Some(Callback::from(back))} onclose={close} onsubmit={submit}>
            <div class="stack">
                if defaults.get().is_some_and(|defaults| !defaults.supported) { { notice("warning", format!("Not available on {}", here()), host.reason.clone()) } }
                { content }
                if busy && shown != Page::Progress { { loading("Checking…") } }
                <ErrorNotice error={error.get()} title={if shown == Page::Progress { "Setup didn’t finish" } else { "Check this step" }} />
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
