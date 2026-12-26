//! What can change on a runner that is already set up, and what starts from its settings: copies, a clone, adopting.

use serde_json::Value;
use yew::prelude::*;

use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::care::*;
use crate::overlay::*;
use crate::shared::*;
use crate::state::*;
use crate::users::*;

pub fn label_list(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|label| !label.is_empty()).map(Into::into).collect()
}

fn review_items(items: &[ReviewItem]) -> Html {
    html! {
        <ul class="review-list">{ for items.iter().enumerate().map(|(index, item)| html! {
            <li key={index}><strong>{ item.title.clone() }</strong>{ format!(" {}", item.detail) }if !item.risk.is_empty() { <em>{ format!(" {}", item.risk) }</em> }</li>
        }) }</ul>
    }
}

#[derive(Clone, Default, PartialEq)]
struct Review {
    title: String,
    request: RunnerRequest,
    plan: RunnerPlan,
    warning: &'static str,
    /// A clone without an account registers with a pasted token.
    needs_token: bool,
    /// Adopting cancels a running job.
    busy: bool,
}

/// Clone and adopt both review a new runner request, then set it up.
#[derive(Clone, PartialEq)]
struct SetupReview {
    profile: AttrValue,
    op: Operation,
    review: S<Option<Review>>,
    token: S<String>,
    force: S<bool>,
    done: S<String>,
    target: S<String>,
    steps: S<Vec<SetupStep>>,
}

#[hook]
fn use_setup_review(profile: AttrValue, name: &str, op: Operation) -> SetupReview {
    let target = use_s(|| name.to_owned());
    let steps = use_progress(&target.get());
    SetupReview { profile, op, target, steps, review: use_d(), token: use_d(), force: use_d(), done: use_d() }
}

impl SetupReview {
    async fn preview(&self, mut review: Review) -> Answer<()> {
        self.token.quiet(String::new());
        self.force.quiet(false);
        review.plan = preview_runner(&review.request, &self.profile).await?;
        self.review.set(Some(review));
        Ok(())
    }

    fn close(&self) {
        self.token.quiet(String::new());
        self.force.quiet(false);
        self.review.set(None);
    }

    fn apply(&self) {
        let Some(review) = self.review.get() else { return };
        let (request, this) = (review.request, self.clone());
        let secret = if review.needs_token { self.token.get().trim().to_owned() } else { String::new() };
        self.op.run(format!("Setting up {}…", request.name), async move {
            this.close();
            this.done.quiet(String::new());
            this.steps.quiet(Vec::new());
            this.target.set(request.name.clone());
            add_runner(&request, &this.profile, &secret).await?;
            this.done.set(format!("{} is set up.", request.name));
            Ok(())
        });
    }

    /// Starts following progress for the runner itself again, after a clone followed the new one.
    fn follow(&self, name: &str) {
        self.done.quiet(String::new());
        self.steps.quiet(Vec::new());
        self.target.set(name.into());
    }

    fn outcome(&self) -> Html {
        let (force, token) = (self.force, self.token);
        let steps = self.steps.get();
        let (closing, applying) = (self.clone(), self.clone());
        html! {
            <>
                { self.op.status() }
                if !self.done.get().is_empty() { { notice("success", self.done.get(), "") } }
                if !steps.is_empty() { { step_list(&steps, "Progress") } }
                if let Some(review) = self.review.get() {
                    <Dialog heading={format!("{}{}", review.title, on_computer())} primary="Apply" danger={review.busy}
                        disabled={!review.plan.supported || (review.needs_token && token.get().trim().is_empty()) || (review.busy && !force.get())}
                        onclose={move |()| closing.close()} onsubmit={move |()| applying.apply()}>
                        if !review.warning.is_empty() { { notice("warning", "Check first", review.warning) } }
                        if review.busy { <Checkbox id="life-force" label="Cancel the running job and adopt now" checked={force.get()} onchange={move |on| force.set(on)} /> }
                        if review.needs_token {
                            <PasswordInput id="life-token" label="Registration token" value={token.get()} onchange={move |value| token.set(value)}
                                helper={format!("Copy it from {} (New runner). It is used once and not saved.", review.request.target.settings_url())} />
                        }
                        if !review.plan.supported { { notice("error", format!("Not supported on {}", here()), review.plan.reason.clone()) } }
                        { review_items(&review.plan.review) }
                    </Dialog>
                }
            </>
        }
    }
}

const MAX_JOBS: i64 = 16;

/// NAME-1 is the runner itself and NAME-2, NAME-3… are its copies (older versions left the runner without a number).
/// They take the same jobs: same target, group and labels. plan_scale in core decides what changes.
fn copies_of<'a>(source: &LocalRunner, all: &'a [LocalRunner]) -> Vec<&'a LocalRunner> {
    let jobs = |runner: &LocalRunner| {
        let request = &runner.record.request;
        let mut labels = request.labels().to_vec();
        labels.sort();
        (request.target.clone(), request.group.clone().unwrap_or_default(), labels)
    };
    let name = source.name();
    let prefix = format!("{}-", name.strip_suffix("-1").unwrap_or(name));
    let number = |runner: &LocalRunner| {
        let digits = runner.name().strip_prefix(&prefix)?;
        (digits.bytes().all(|byte| byte.is_ascii_digit()) && !digits.starts_with('0')).then(|| digits.parse::<u64>().ok()).flatten().filter(|number| *number > 1)
    };
    let mut copies: Vec<_> = all.iter().filter_map(|runner| Some((number(runner)?, runner))).filter(|(_, runner)| jobs(runner) == jobs(source)).collect();
    copies.sort_by_key(|(number, _)| *number);
    copies.into_iter().map(|(_, runner)| runner).collect()
}

#[derive(Clone, Default, PartialEq)]
struct ScalePlan {
    scale: RunnerScale,
    setup: Option<RunnerPlan>,
}

#[derive(Properties, PartialEq)]
pub struct RunnerSettingsProps {
    pub runner: LocalRunner,
    pub all: Vec<LocalRunner>,
    #[prop_or_default]
    pub linux: bool,
    pub profile: AttrValue,
    /// The new name, and what to say about it.
    pub onrenamed: Callback<(String, String)>,
}

/// A GitHub runner takes one job at a time, so more jobs at once means more runners with the same settings.
#[component]
fn ConcurrentJobs(props: &RunnerSettingsProps) -> Html {
    let op = use_operation();
    let name = props.runner.name().to_owned();
    let copies: Vec<String> = copies_of(&props.runner, &props.all).iter().map(|runner| runner.name().to_owned()).collect();
    let source = props.all.iter().find(|item| item.name() != name && copies_of(item, &props.all).iter().any(|copy| copy.name() == name));
    let now = copies.len() as i64 + 1;
    let typed = use_s(|| now.to_string());
    let plan = use_d::<Option<ScalePlan>>();
    let rename = use_s(|| true);
    let force = use_d::<bool>();
    let registration = use_d::<String>();
    let removal = use_d::<String>();
    let done = use_d::<String>();
    use_effect_with(now, move |now| typed.set(now.to_string()));
    let jobs = typed.get().trim().parse::<i64>().unwrap_or_default();
    let valid = (1..=MAX_JOBS).contains(&jobs);
    let account = props.profile.clone();
    let offline = account.is_empty();
    let close = move || {
        registration.quiet(String::new());
        removal.quiet(String::new());
        plan.set(None);
    };

    let prepare = {
        let (name, account) = (name.clone(), account.clone());
        move |_| {
            let (name, account) = (name.clone(), account.clone());
            op.run("Checking…", async move {
                done.quiet(String::new());
                force.quiet(false);
                rename.quiet(true);
                let scale = plan_runner_scale(&name, jobs).await?;
                let setup = match scale.add.first() {
                    Some(first) => Some(preview_runner(first, &account).await?),
                    None => None,
                };
                plan.set(Some(ScalePlan { scale, setup }));
                Ok(())
            });
        }
    };
    let apply = {
        let (name, all, onrenamed) = (name.clone(), props.all.clone(), props.onrenamed.clone());
        move |()| {
            let Some(ScalePlan { scale, .. }) = plan.get() else { return };
            let pasted = |token: S<String>| if offline { token.get().trim().to_owned() } else { String::new() };
            let (registration, removal, force) = (pasted(registration), pasted(removal), force.get());
            let to = Some(scale.rename).filter(|to| rename.get() && !to.is_empty());
            let (name, all, account, onrenamed) = (name.clone(), all.clone(), account.clone(), onrenamed.clone());
            close();
            let label = if !scale.add.is_empty() { "Adding runners…" } else if !scale.remove.is_empty() { "Removing runners…" } else { "Renaming…" };
            op.run(label, async move {
                let mut current = String::new();
                let mut left = Vec::new();
                let work = async {
                    for request in &scale.add {
                        current = request.name.clone();
                        add_runner(request, &account, &registration).await?;
                    }
                    for copy in &scale.remove {
                        current = copy.clone();
                        let record = all.iter().find(|item| item.name() == copy).map(|item| &item.record);
                        let options = RemoveOptions {
                            unregister: record.is_none_or(|record| record.registered),
                            delete_workspace: true,
                            delete_user: record.is_some_and(|record| record.request.create_user),
                            force,
                        };
                        let result = remove_runner(copy, &options, &account, &removal).await?;
                        left.extend(result.left.iter().map(|text| format!("{copy}: {text}")));
                    }
                    if let Some(to) = &to {
                        current = name.clone();
                        rename_runner(&name, to, &account, &registration, &removal, force).await?;
                    }
                    Ok(())
                };
                let answer: Answer<()> = work.await;
                if let Err(failure) = answer {
                    let text = format!("Stopped at {current}; changes made before it are kept. {failure}");
                    // This page is gone with the old name, so the next one says it.
                    let Some(moved) = renamed_to(&text) else { return Err(text) };
                    onrenamed.emit((moved, text));
                    return Ok(());
                }
                let mut text = if jobs == 1 { "Takes one job at a time.".to_owned() } else { format!("Takes up to {jobs} jobs at the same time.") };
                if !left.is_empty() {
                    text += &format!(" Left behind: {}", left.join("; "));
                }
                match to {
                    Some(to) => onrenamed.emit((to.clone(), format!("{text} Renamed {name} to {to}."))),
                    None => done.set(text),
                }
                Ok(())
            });
        }
    };

    let dialog = |ScalePlan { scale, setup }: ScalePlan| {
        let names: Vec<String> = scale.add.iter().map(|request| request.name.clone()).chain(scale.remove.iter().cloned()).collect();
        let (adds, removes) = (!scale.add.is_empty(), !scale.remove.is_empty());
        let renaming = !scale.rename.is_empty() && rename.get();
        let needs_registration = offline && (adds || renaming);
        let needs_removal = offline && (removes || renaming);
        let unsupported = setup.as_ref().filter(|setup| !setup.supported);
        let primary = if adds && removes {
            "Apply".to_owned()
        } else if names.is_empty() {
            "Rename runner".to_owned()
        } else {
            format!("{} {} runner{}", if adds { "Add" } else { "Remove" }, names.len(), if names.len() == 1 { "" } else { "s" })
        };
        let settings = props.runner.target().settings_url();
        let missing = |token: S<String>| token.get().trim().is_empty();
        html! {
            <Dialog heading={format!("{} at the same time{}", if jobs == 1 { "One job".to_owned() } else { format!("Up to {jobs} jobs") }, on_computer())} danger={removes} {primary}
                disabled={unsupported.is_some() || (names.is_empty() && !renaming) || (needs_registration && missing(registration)) || (needs_removal && missing(removal) && !force.get())}
                onclose={move |()| close()} onsubmit={apply.clone()}>
                if adds { <p>{ format!("Adds {}.", names[..scale.add.len()].join(", ")) }</p> }
                if removes { <p>{ format!("Removes {}. A runner that is running a job is not removed unless you force it.", scale.remove.join(", ")) }</p> }
                if let Some(setup) = unsupported { { notice("error", format!("Not supported on {}", here()), setup.reason.clone()) } }
                if !scale.rename.is_empty() {
                    <Checkbox id="jobs-rename" label={format!("Rename {name} to {}", scale.rename)} checked={rename.get()} onchange={move |on| rename.set(on)}
                        helper="So that all of them are numbered. GitHub can’t rename a runner: it is registered again and its service restarts." />
                }
                if removes || renaming { <Checkbox id="jobs-force" label="Force: cancel running jobs and go on if a step fails" checked={force.get()} onchange={move |on| force.set(on)} /> }
                { review_items(&scale.review) }
                if let Some(setup) = &setup {
                    <p>{ if scale.add.len() > 1 { format!("The changes for {}; the others are set up the same way, each with its own name and work folder:", names[0]) } else { format!("The changes for {}:", names[0]) } }</p>
                    { review_items(&setup.review) }
                }
                if needs_registration {
                    <PasswordInput id="jobs-token" label="Registration token" value={registration.get()} onchange={move |value| registration.set(value)}
                        helper={format!("Copy it from {settings} (New runner). It is used for these runners and not saved.")} />
                }
                if needs_removal {
                    <PasswordInput id="jobs-removal-token" label="Removal token" value={removal.get()} onchange={move |value| removal.set(value)}
                        helper={format!("Copy it from {settings} (a runner, then Remove). It is not saved.")} />
                }
            </Dialog>
        }
    };
    html! {
        <>
            <h2 class="section-heading">{ "Jobs at the same time" }</h2>
            if let Some(source) = source {
                <p>{ format!("This runner is one of the copies of {}. Change the number of jobs there.", source.name()) }</p>
            } else if props.runner.record.request.is_jit() {
                <p>{ "A just-in-time runner takes one job at a time. Clone it to serve more." }</p>
            } else {
                <NumberInput id="life-jobs" label="Jobs at the same time" min={1} max={MAX_JOBS} value={typed.get()} disabled={op.is_busy()} invalid={if valid { String::new() } else { format!("Enter a number from 1 to {MAX_JOBS}.") }}
                    helper="A GitHub runner takes one job at a time, so the app adds numbered copies of this runner with the same settings, under the same user. They share this computer’s processor, memory and disk." onchange={move |value| typed.set(value)} />
                if !copies.is_empty() { <p class="helper">{ format!("Copies: {}. Later changes to this runner’s settings don’t reach them; one with other labels no longer counts here.", copies.join(", ")) }</p> }
                <Button size="sm" disabled={!valid || jobs == now || op.is_busy()} onclick={prepare}>{ "Review change" }</Button>
            }
            { op.status() }
            if !done.get().is_empty() { { notice("success", done.get(), "") } }
            { plan.get().map(dialog).unwrap_or_default() }
        </>
    }
}

/// The folders a runner may use besides its own, as they are typed.
#[derive(Properties, PartialEq)]
pub struct FoldersProps {
    pub id: &'static str,
    pub legend: AttrValue,
    pub value: Vec<FolderGrant>,
    pub onchange: Callback<Vec<FolderGrant>>,
    #[prop_or_default]
    pub children: Html,
}

#[component]
pub fn Folders(props: &FoldersProps) -> Html {
    let id = props.id;
    let edit = |index: usize, change: fn(&mut FolderGrant, String)| {
        let (value, onchange) = (props.value.clone(), props.onchange.clone());
        move |text: String| {
            let mut value = value.clone();
            change(&mut value[index], text);
            onchange.emit(value);
        }
    };
    let resized = |change: Box<dyn Fn(&mut Vec<FolderGrant>)>| {
        let (value, onchange) = (props.value.clone(), props.onchange.clone());
        move |_: MouseEvent| {
            let mut value = value.clone();
            change(&mut value);
            onchange.emit(value);
        }
    };
    html! {
        <fieldset class="stack-tight">
            <legend class="cds--label">{ props.legend.clone() }</legend>
            { props.children.clone() }
            <>{ for props.value.iter().enumerate().map(|(index, folder)| html! {
                <div class="form-row" key={index}>
                    <div class="field"><TextInput id={format!("{id}-folder-{index}")} label={format!("Folder {}", index + 1)} value={folder.path.clone()} onchange={edit(index, |folder, text| folder.path = text)} /></div>
                    <div class="field field--narrow"><Select id={format!("{id}-access-{index}")} label="Access" value={folder.access.clone()} items={vec![choice("read", "Read only"), choice("write", "Read and write")]}
                        onchange={edit(index, |folder, text| folder.access = text)} /></div>
                    <Button kind="ghost" size="md" onclick={resized(Box::new(move |value| drop(value.remove(index))))}>{ format!("Remove folder {}", index + 1) }</Button>
                </div>
            }) }</>
            <div><Button kind="tertiary" size="sm" onclick={resized(Box::new(|value| value.push(FolderGrant { path: String::new(), access: "read".into() })))}>{ "Add folder" }</Button></div>
        </fieldset>
    }
}

#[component]
pub fn RunnerSettings(props: &RunnerSettingsProps) -> Html {
    let op = use_operation();
    let current = props.runner.record.request.clone();
    let name = current.name.clone();
    let setup = use_setup_review(props.profile.clone(), &name, op);
    let labels = use_d::<String>();
    let group = use_d::<String>();
    let boot = use_d::<bool>();
    let docker = use_d::<bool>();
    let web = use_d::<bool>();
    let folders = use_d::<Vec<FolderGrant>>();
    let job_settings = use_d::<JobSettings>();
    let policy = use_s(|| "wait".to_owned());
    let waiting = use_waiting();
    let clone_name = use_d::<String>();
    let clone_user = use_s(|| if current.create_user { UserChoice::default() } else { UserChoice { existing: true, user: current.user.clone() } });
    // Consent to cancel covers the job it was given for, not a later one.
    use_effect_with(props.runner.service.busy, move |_| policy.set("wait".into()));
    // Follows the saved settings, not each refresh of the list: that would discard what is being typed. In a memo, so the
    // first render has them too.
    use_memo(current.clone(), move |request| {
        labels.quiet(request.labels().join(", "));
        group.quiet(request.group.clone().unwrap_or_default());
        boot.quiet(request.start_at_boot);
        docker.quiet(request.docker.unwrap_or_default());
        web.quiet(request.outbound.as_deref() == Some("web"));
        folders.quiet(request.folders.clone().unwrap_or_default());
        job_settings.quiet(JobSettings::of(request));
    });

    let unknown = props.runner.job_unknown();
    let risky = props.runner.job_at_risk() || needs_force(&op.error.get());
    let chosen = if unknown && policy.get() == "wait" { String::new() } else { policy.get() };
    let busy = op.is_busy();
    let reconfigure = {
        let (setup, current, waiting, chosen, account) = (setup.clone(), current.clone(), waiting.clone(), chosen.clone(), props.profile.clone());
        move |_| {
            let (setup, mut want, waiting, account) = (setup.clone(), current.clone(), waiting.clone(), account.clone());
            want.labels = Some(label_list(&labels.get()));
            want.group = Some(group.get());
            want.start_at_boot = boot.get();
            want.docker = Some(docker.get());
            want.docker_rootful = Some(docker.get() && current.docker_rootful.unwrap_or_default());
            want.folders = Some(folders.get().into_iter().map(|folder| FolderGrant { path: folder.path.trim().into(), ..folder }).collect());
            want.outbound = Some(if web.get() { "web" } else { "" }.into());
            job_settings.get().put_in(&mut want);
            let (force, wait) = (risky && chosen == "cancel", risky && chosen == "wait");
            op.run("Reconfiguring…", async move {
                setup.follow(&want.name);
                waiting.follow(reconfigure_runner(&want, &account, force, if wait { &waiting.id } else { "" })).await?;
                policy.set("wait".into());
                setup.done.set(format!("{} was reconfigured.", want.name));
                Ok(())
            });
        }
    };
    let clone = {
        let (setup, account, name) = (setup.clone(), props.profile.clone(), name.clone());
        move |_| {
            let (setup, account, name) = (setup.clone(), account.clone(), name.clone());
            let (to, UserChoice { existing, user }) = (clone_name.get(), clone_user.get());
            op.run("Copying settings…", async move {
                let mut request = clone_runner_request(&name, &to).await?;
                request.user = if user.trim().is_empty() { suggested(&to) } else { user.trim().into() };
                request.create_user = !existing;
                let offline = account.is_empty();
                if request.is_jit() && offline {
                    return Err("A just-in-time runner registers through an account for each job: choose an account in the top bar.".into());
                }
                setup.preview(Review { title: format!("Clone {name} as {to}"), needs_token: offline && !request.is_jit(), request, ..Review::default() }).await
            });
        }
    };
    let stop = waiting.clone();
    let invalid = folders.get().iter().any(|folder| folder.path.trim().is_empty()) || !job_settings.get().valid();
    html! {
        <section class="ops-panel" aria-label="Settings">
            <ConcurrentJobs runner={props.runner.clone()} all={props.all.clone()} profile={props.profile.clone()} onrenamed={props.onrenamed.clone()} />
            <h2 class="section-heading">{ "Labels and access" }</h2>
            <TextInput id="life-labels" label="Custom labels (comma-separated)" value={labels.get()} onchange={move |value| labels.set(value)} />
            if current.target.scope != "repo" { <TextInput id="life-group" label="Runner group" value={group.get()} onchange={move |value| group.set(value)} /> }
            <Checkbox id="life-boot" label="Start when the computer starts" checked={boot.get()} disabled={current.is_jit()} onchange={move |on| boot.set(on)} />
            <Checkbox id="life-docker" label="Let jobs use Docker" checked={docker.get()} onchange={move |on| docker.set(on)} />
            <Checkbox id="life-web" label="Only allow DNS, HTTP and HTTPS ports out (any host)" checked={web.get()} onchange={move |on| web.set(on)} />
            <Folders id="life" legend="Extra folders the runner can use" value={folders.get()} onchange={move |value| folders.set(value)} />
            <JobSettingsFields id="life" value={job_settings.get()} onchange={move |value| job_settings.set(value)} linux={props.linux} />
            if risky {
                <p class="helper">{ "Saving restarts the service. New labels and the runner group apply on GitHub at once, also when the rest waits." }</p>
                <JobChoice id="life-job" value={chosen.clone()} onchange={move |value| policy.set(value)} can_wait={!unknown} disabled={busy} cancel="Cancel a running job and save now" />
            }
            <div class="toolbar">
                <Button size="sm" disabled={busy || invalid || (risky && chosen.is_empty())} onclick={reconfigure}>{ "Save changes" }</Button>
                if waiting.on() {
                    { loading("Waiting for the job to finish… Leaving this page stops waiting.") }
                    <Button size="sm" kind="tertiary" onclick={move |_| stop.stop()}>{ "Stop waiting" }</Button>
                }
            </div>
            <h2 class="section-heading">{ "Clone" }</h2>
            <p>{ "Sets up another runner with these settings under a name of your choice." }</p>
            <TextInput id="life-clone" label="New runner name" value={clone_name.get()} onchange={move |value: String| clone_name.set(value.trim().into())} />
            <UserPicker id="life-clone-user" legend="Run the clone’s jobs as" all={props.all.clone()} value={clone_user.get()} policies={Policies::of(&current)} placeholder={if clone_name.get().is_empty() { String::new() } else { suggested(&clone_name.get()) }} onchange={move |value| clone_user.set(value)} />
            <Button size="sm" kind="secondary" disabled={clone_name.get().is_empty() || clone_user.get().unnamed() || busy} onclick={clone}>{ "Review clone" }</Button>
            if props.profile.is_empty() { <p class="helper">{ "Without an account, the review asks for a registration token copied from GitHub." }</p> }
            { setup.outcome() }
        </section>
    }
}

#[derive(Properties, PartialEq)]
pub struct AdoptRunnerProps {
    pub profile: AttrValue,
}

#[component]
pub fn AdoptRunner(props: &AdoptRunnerProps) -> Html {
    let op = use_operation();
    let setup = use_setup_review(props.profile.clone(), "", op);
    let folder = use_d::<String>();
    let user = use_d::<UserChoice>();
    let all = use_d::<Vec<LocalRunner>>();
    let profile = use_s(|| "restricted".to_owned());
    let docker = use_d::<bool>();
    use_effect_with((), move |()| {
        let asked = local_runners("");
        go(async move {
            // Without the list, a user can still be typed.
            if let Ok(read) = asked.await {
                all.set(read);
            }
        });
    });
    // Same choices as ghrunner runner adopt --user, --profile and --docker; without an account it runs as --offline.
    let adopt = {
        let (setup, account) = (setup.clone(), props.profile.clone());
        move |_| {
            let (setup, account) = (setup.clone(), account.clone());
            op.run("Reading the runner folder…", async move {
                let found = adopt_runner_request(folder.get().trim(), &account).await?;
                let mut request = found.request;
                request.profile = Some(profile.get());
                request.docker = Some(docker.get());
                request.docker_rootful = Some(false);
                let UserChoice { existing, user } = user.get();
                if !user.trim().is_empty() {
                    request.user = user.trim().into();
                    request.create_user = !existing;
                }
                let warning = if found.busy {
                    "This runner is running a job; adopting it now cancels the job."
                } else if found.checked {
                    ""
                } else {
                    "No account is chosen: custom labels aren’t kept and GitHub isn’t asked whether the runner is idle."
                };
                setup.preview(Review { title: format!("Adopt {}", request.name), request, busy: found.busy, warning, ..Review::default() }).await
            });
        }
    };
    html! {
        <section class="ops-panel" aria-labelledby="adopt-heading">
            <h2 id="adopt-heading" class="section-heading">{ "Adopt a runner set up by hand" }</h2>
            <p>{ "To reconfigure or clone a runner, open it in Runners and choose Settings." }</p>
            <TextInput id="life-adopt" label="Runner folder (absolute path)" value={folder.get()} onchange={move |value| folder.set(value)} />
            <Select id="life-adopt-profile" label="Profile" value={profile.get()} items={vec![choice("restricted", "Restricted (no login, SSH or sudo)"), choice("standard", "Standard")]} onchange={move |value| profile.set(value)} />
            <UserPicker id="life-adopt-user" legend="Run its jobs as" all={all.get()} value={user.get()} policies={Policies { standard: profile.get() == "standard", ..Policies::default() }} placeholder="ghr- and the runner’s name" onchange={move |value| user.set(value)} />
            <Checkbox id="life-adopt-docker" label="Let jobs use rootless Docker" checked={docker.get()} onchange={move |on| docker.set(on)} />
            <Button size="sm" kind="secondary" disabled={folder.get().trim().is_empty() || user.get().unnamed() || op.is_busy()} onclick={adopt}>{ "Review adoption" }</Button>
            { setup.outcome() }
        </section>
    }
}

/// The text of a value of a JSON object, for tables.
pub fn plain(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runner(name: &str, label: &str) -> LocalRunner {
        let mut runner = LocalRunner::default();
        runner.record.request.name = name.into();
        runner.record.request.labels = Some(vec![label.into()]);
        runner
    }

    #[test]
    fn copies_are_numbered_and_take_the_same_jobs() {
        let all = [runner("ci-1", "x"), runner("ci-10", "x"), runner("ci-2", "x"), runner("ci-3", "other"), runner("ci-02", "x"), runner("ci-2b", "x")];
        let names = |source: &LocalRunner| copies_of(source, &all).iter().map(|copy| copy.name().to_owned()).collect::<Vec<_>>();
        assert_eq!(names(&all[0]), ["ci-2", "ci-10"]);
        assert_eq!(names(&runner("ci", "x")), ["ci-2", "ci-10"]);
        assert!(names(&all[2]).is_empty());
    }
}
