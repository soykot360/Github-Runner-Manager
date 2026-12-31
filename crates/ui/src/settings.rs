//! What can change on a runner that is already set up, and what starts from its settings: copies, a clone, adopting.

use serde_json::Value;
use yew::prelude::*;

use crate::dialogs::count_of;
use crate::i18n::{t, tr};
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
        self.op.run(tr!("Setting up {0}…", request.name), async move {
            this.close();
            this.done.quiet(String::new());
            this.steps.quiet(Vec::new());
            this.target.set(request.name.clone());
            add_runner(&request, &this.profile, &secret).await?;
            this.done.set(tr!("{0} is set up.", request.name));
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
                if !steps.is_empty() { { step_list(&steps, t("Progress")) } }
                if let Some(review) = self.review.get() {
                    <Dialog heading={format!("{}{}", review.title, on_computer())} primary={t("Apply")} danger={review.busy}
                        disabled={!review.plan.supported || (review.needs_token && token.get().trim().is_empty()) || (review.busy && !force.get())}
                        onclose={move |()| closing.close()} onsubmit={move |()| applying.apply()}>
                        if !review.warning.is_empty() { { notice("warning", t("Check first"), review.warning) } }
                        if review.busy { <Checkbox id="life-force" label={t("Cancel the running job and adopt now")} checked={force.get()} onchange={move |on| force.set(on)} /> }
                        if review.needs_token {
                            <PasswordInput id="life-token" label={t("Registration token")} value={token.get()} onchange={move |value| token.set(value)}
                                helper={tr!("Copy it from {0} (New runner). It is used once and not saved.", review.request.target.settings_url())} />
                        }
                        if !review.plan.supported { { notice("error", tr!("Not supported on {0}", here()), review.plan.reason.clone()) } }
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
pub fn copies_of<'a>(source: &LocalRunner, all: &'a [LocalRunner]) -> Vec<&'a LocalRunner> {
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
    let mut copies: Vec<_> = all.iter().filter_map(|runner| Some((number(runner)?, runner))).filter(|(_, runner)| !runner.removed() && jobs(runner) == jobs(source)).collect();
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
    /// What the runner's computer offers.
    #[prop_or_default]
    pub host: RunnerDefaults,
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
            op.run(t("Checking…"), async move {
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
            let label = if !scale.add.is_empty() { t("Adding runners…") } else if !scale.remove.is_empty() { t("Removing runners…") } else { t("Renaming…") };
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
                    let text = tr!("Stopped at {0}; changes made before it are kept. {1}", current, failure);
                    // This page is gone with the old name, so the next one says it.
                    let Some(moved) = renamed_to(&text) else { return Err(text) };
                    onrenamed.emit((moved, text));
                    return Ok(());
                }
                let mut text = if jobs == 1 { t("Takes one job at a time.").to_owned() } else { tr!("Takes up to {0} jobs at the same time.", jobs) };
                if !left.is_empty() {
                    text += &tr!(" Left behind: {0}", left.join("; "));
                }
                match to {
                    Some(to) => onrenamed.emit((to.clone(), tr!("{0} Renamed {1} to {2}.", text, name, to))),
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
            t("Apply").to_owned()
        } else if names.is_empty() {
            t("Rename runner").to_owned()
        } else {
            format!("{} {}", if adds { t("Add") } else { t("Remove") }, count_of(names.len(), "runner"))
        };
        let settings = props.runner.target().settings_url();
        let missing = |token: S<String>| token.get().trim().is_empty();
        html! {
            <Dialog heading={tr!("{0} at the same time{1}", if jobs == 1 { t("One job").to_owned() } else { tr!("Up to {0} jobs", jobs) }, on_computer())} danger={removes} {primary}
                disabled={unsupported.is_some() || (names.is_empty() && !renaming) || (needs_registration && missing(registration)) || (needs_removal && missing(removal) && !force.get())}
                onclose={move |()| close()} onsubmit={apply.clone()}>
                if adds { <p>{ tr!("Adds {0}.", names[..scale.add.len()].join(", ")) }</p> }
                if removes { <p>{ tr!("Removes {0}. A runner that is running a job is not removed unless you force it.", scale.remove.join(", ")) }</p> }
                if let Some(setup) = unsupported { { notice("error", tr!("Not supported on {0}", here()), setup.reason.clone()) } }
                if !scale.rename.is_empty() {
                    <Checkbox id="jobs-rename" label={tr!("Rename {0} to {1}", name, scale.rename)} checked={rename.get()} onchange={move |on| rename.set(on)}
                        helper={t("So that all of them are numbered. GitHub can’t rename a runner: it is registered again and its service restarts.")} />
                }
                if removes || renaming { <Checkbox id="jobs-force" label={t("Force: cancel running jobs and go on if a step fails")} checked={force.get()} onchange={move |on| force.set(on)} /> }
                { review_items(&scale.review) }
                if let Some(setup) = &setup {
                    <p>{ if scale.add.len() > 1 { tr!("The changes for {0}; the others are set up the same way, each with its own name and work folder:", names[0]) } else { tr!("The changes for {0}:", names[0]) } }</p>
                    { review_items(&setup.review) }
                }
                if needs_registration {
                    <PasswordInput id="jobs-token" label={t("Registration token")} value={registration.get()} onchange={move |value| registration.set(value)}
                        helper={tr!("Copy it from {0} (New runner). It is used for these runners and not saved.", settings)} />
                }
                if needs_removal {
                    <PasswordInput id="jobs-removal-token" label={t("Removal token")} value={removal.get()} onchange={move |value| removal.set(value)}
                        helper={tr!("Copy it from {0} (a runner, then Remove). It is not saved.", settings)} />
                }
            </Dialog>
        }
    };
    html! {
        <>
            <h2 class="section-heading">{ t("Jobs at the same time") }</h2>
            if let Some(source) = source {
                <p>{ tr!("This runner is one of the copies of {0}. Change the number of jobs and the settings there: saving them changes this runner too.", source.name()) }</p>
            } else if props.runner.record.request.is_jit() {
                <p>{ t("A just-in-time runner takes one job at a time. Clone it to serve more.") }</p>
            } else {
                <NumberInput id="life-jobs" label={t("Jobs at the same time")} min={1} max={MAX_JOBS} value={typed.get()} disabled={op.is_busy()} invalid={if valid { String::new() } else { tr!("Enter a number from 1 to {0}.", MAX_JOBS) }}
                    helper={t("A GitHub runner takes one job at a time, so the app adds numbered copies of this runner with the same settings, under the same user. They share this computer’s processor, memory and disk.")} onchange={move |value| typed.set(value)} />
                if !copies.is_empty() { <p class="helper">{ tr!("Copies: {0}. They get every change you save here, but keep their name and work folder.", copies.join(", ")) }</p> }
                <Button size="sm" disabled={!valid || jobs == now || op.is_busy()} onclick={prepare}>{ t("Review change") }</Button>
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
                    <div class="field"><FolderInput id={format!("{id}-folder-{index}")} label={tr!("Folder {0}", index + 1)} value={folder.path.clone()} onchange={edit(index, |folder, text| folder.path = text)} /></div>
                    <div class="field field--narrow"><Select id={format!("{id}-access-{index}")} label={t("Access")} value={folder.access.clone()} items={vec![choice("read", t("Read only")), choice("write", t("Read and write"))]}
                        onchange={edit(index, |folder, text| folder.access = text)} /></div>
                    <Button kind="ghost" size="md" onclick={resized(Box::new(move |value| drop(value.remove(index))))}>{ tr!("Remove folder {0}", index + 1) }</Button>
                </div>
            }) }</>
            <div><Button kind="tertiary" size="sm" onclick={resized(Box::new(|value| value.push(FolderGrant { path: String::new(), access: "read".into() })))}>{ t("Add folder") }</Button></div>
        </fieldset>
    }
}

/// A change waiting for its review.
#[derive(Clone, PartialEq)]
struct Change {
    want: RunnerRequest,
    review: Vec<ReviewItem>,
    registers: bool,
}

fn url_of(target: &Target) -> String {
    format!("https://github.com/{}", target.name)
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
    let url = use_d::<String>();
    let mode = use_d::<String>(); // stay, ephemeral or jit
    let updates_off = use_d::<bool>();
    let user = use_d::<UserChoice>();
    let workspace = use_d::<String>();
    let standard = use_d::<bool>();
    let docker = use_d::<String>();
    let plan = use_d::<Option<Change>>(); // shown before a change that does more than restart the service
    let token = use_d::<String>();
    let outbound = use_d::<String>();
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
        url.quiet(url_of(&request.target));
        mode.quiet(if request.is_jit() { "jit" } else if request.ephemeral == Some(true) { "ephemeral" } else { "stay" }.into());
        updates_off.quiet(request.disable_update.unwrap_or_default());
        user.quiet(UserChoice { existing: true, user: request.user.clone() });
        workspace.quiet(request.workspace.clone().unwrap_or_default());
        standard.quiet(request.profile.as_deref() == Some("standard"));
        docker.quiet(docker_of(request).into());
        outbound.quiet(request.outbound.clone().unwrap_or_default());
        folders.quiet(request.folders.clone().unwrap_or_default());
        job_settings.quiet(JobSettings::of(request));
    });

    // A change reaches the copies too, so what they do counts as well.
    let copies = copies_of(&props.runner, &props.all);
    let together: Vec<&LocalRunner> = copies.iter().copied().chain([&props.runner]).collect();
    let unknown = together.iter().any(|runner| runner.job_unknown());
    let risky = together.iter().any(|runner| runner.job_at_risk()) || needs_force(&op.error.get());
    let jit = mode.get() == "jit";
    let moves = !url.get().trim().trim_end_matches('/').eq_ignore_ascii_case(&url_of(&current.target));
    let registers = !jit && together.iter().any(|runner| {
        let now = &runner.record.request;
        now.is_jit() || runner.record.registered && (moves || (mode.get() == "ephemeral") != (now.ephemeral == Some(true)) || updates_off.get() != now.disable_update.unwrap_or_default())
    });
    // A token for a new registration lasts an hour, which a job can outlast.
    let can_wait = !unknown && !registers;
    let chosen = if !can_wait && policy.get() == "wait" { String::new() } else { policy.get() };
    let busy = op.is_busy();
    let os = AttrValue::from(props.host.os.clone());
    let own = suggested(&os, &name);
    let now_user = {
        let UserChoice { existing, user } = user.get();
        if user.trim().is_empty() && !existing { own.clone() } else { user.trim().to_owned() }
    };
    let shares: Vec<String> = props.all.iter().filter(|other| !together.iter().any(|one| one.name() == other.name()) && !other.removed() && other.record.request.user == current.user).map(|other| other.name().to_owned()).collect();
    let reviewed = !copies.is_empty() || registers || moves || jit != current.is_jit() || now_user != current.user || !user.get().existing || workspace.get().trim() != current.workspace.as_deref().unwrap_or_default()
        || standard.get() != (current.profile.as_deref() == Some("standard")) || docker.get() != docker_of(&current);
    let save = {
        let (setup, waiting, chosen, account) = (setup.clone(), waiting.clone(), chosen.clone(), props.profile.clone());
        let copies: Vec<String> = copies.iter().map(|copy| copy.name().to_owned()).collect();
        move |want: RunnerRequest| {
            let (setup, waiting, account, copies) = (setup.clone(), waiting.clone(), account.clone(), copies.clone());
            let (force, wait) = (risky && chosen == "cancel", risky && chosen == "wait");
            let pasted = if account.is_empty() { token.get().trim().to_owned() } else { String::new() };
            token.quiet(String::new());
            plan.set(None);
            op.run(t("Reconfiguring…"), async move {
                setup.follow(&want.name);
                let done = waiting.follow(reconfigure_runner(&want, &account, force, &pasted, if wait { &waiting.id } else { "" })).await?;
                policy.set("wait".into());
                let left = if done.left.is_empty() { String::new() } else { format!(" {}", done.left.join("; ")) };
                let done = if copies.is_empty() { tr!("{0} was reconfigured.", want.name) } else { tr!("{0} was reconfigured, and its copies {1} too.", want.name, copies.join(", ")) };
                setup.done.set(done + &left);
                Ok(())
            });
        }
    };
    let reconfigure = {
        let (save, current, now_user) = (save.clone(), current.clone(), now_user.clone());
        move |_: MouseEvent| {
            let (save, mut want) = (save.clone(), current.clone());
            want.labels = Some(label_list(&labels.get()));
            want.group = Some(group.get());
            want.start_at_boot = boot.get() && !jit;
            if jit != current.is_jit() {
                want.jit = Some(jit);
            }
            if (mode.get() == "ephemeral") != (current.ephemeral == Some(true)) {
                want.ephemeral = Some(mode.get() == "ephemeral");
            }
            if updates_off.get() != current.disable_update.unwrap_or_default() {
                want.disable_update = Some(updates_off.get());
            }
            if now_user != current.user {
                (want.user, want.create_user) = (now_user.clone(), !user.get().existing);
            }
            if workspace.get().trim() != current.workspace.as_deref().unwrap_or_default() {
                want.workspace = Some(workspace.get().trim().into());
            }
            if standard.get() != (current.profile.as_deref() == Some("standard")) {
                want.profile = Some(if standard.get() { "standard" } else { "restricted" }.into());
            }
            want.docker = Some(docker.get() != "none");
            want.docker_rootful = Some(docker.get() == "rootful");
            want.folders = Some(folders.get().into_iter().map(|folder| FolderGrant { path: folder.path.trim().into(), ..folder }).collect());
            want.outbound = Some(outbound.get());
            job_settings.get().put_in(&mut want);
            if !reviewed {
                return save(want);
            }
            op.run(t("Checking…"), async move {
                if moves {
                    want.target = parse_runner_target(url.get().trim(), &want.name).await?.target;
                    if want.target.scope == "repo" {
                        want.group = None;
                    }
                }
                let review = plan_reconfigure(&want).await?;
                token.quiet(String::new());
                plan.set(Some(Change { want, review, registers }));
                Ok(())
            });
        }
    };
    let clone = {
        let (setup, account, name, os) = (setup.clone(), props.profile.clone(), name.clone(), os.clone());
        move |_| {
            let (setup, account, name, os) = (setup.clone(), account.clone(), name.clone(), os.clone());
            let (to, UserChoice { existing, user }) = (clone_name.get(), clone_user.get());
            op.run(t("Copying settings…"), async move {
                let mut request = clone_runner_request(&name, &to).await?;
                request.user = if user.trim().is_empty() { suggested(&os, &to) } else { user.trim().into() };
                request.create_user = !existing;
                let offline = account.is_empty();
                if request.is_jit() && offline {
                    return Err(t("A just-in-time runner registers through an account for each job: choose an account in the top bar.").into());
                }
                setup.preview(Review { title: tr!("Clone {0} as {1}", name, to), needs_token: offline && !request.is_jit(), request, ..Review::default() }).await
            });
        }
    };
    let stop = waiting.clone();
    let mut just_in_time = choice("jit", t("Just in time: an account registers it for each job"));
    just_in_time.disabled = props.profile.is_empty() && !jit;
    let invalid = url.get().trim().is_empty() || now_user.is_empty() || jit && !current.is_jit() && props.profile.is_empty()
        || !user.get().existing && now_user == current.user
        || folders.get().iter().any(|folder| folder.path.trim().is_empty()) || !job_settings.get().valid();
    html! {
        <section class="ops-panel" aria-label={t("Settings")}>
            <ConcurrentJobs runner={props.runner.clone()} all={props.all.clone()} profile={props.profile.clone()} onrenamed={props.onrenamed.clone()} />
            <h2 class="section-heading">{ t("Where it runs jobs") }</h2>
            <TextInput id="life-url" label={t("Repository or organization URL")} value={url.get()} onchange={move |value| url.set(value)}
                helper={if moves { t("The runner leaves the old place and registers here under the same name.") } else { "" }} />
            <h2 class="section-heading">{ t("Labels and startup") }</h2>
            <TextInput id="life-labels" label={t("Custom labels (comma-separated)")} value={labels.get()} onchange={move |value| labels.set(value)} />
            if current.target.scope != "repo" { <TextInput id="life-group" label={t("Runner group")} value={group.get()} onchange={move |value| group.set(value)} /> }
            <RadioGroup legend={t("How it takes jobs")} name="life-mode" value={mode.get()} onchange={move |value| mode.set(value)}
                items={vec![("life-mode-stay".into(), choice("stay", t("One job after another"))), ("life-mode-ephemeral".into(), choice("ephemeral", t("Ephemeral: take one job, then unregister"))),
                    ("life-mode-jit".into(), just_in_time)]} />
            <Checkbox id="life-boot" label={t("Start when the computer starts")} checked={!jit && boot.get()} disabled={jit} onchange={move |on| boot.set(on)} />
            <Checkbox id="life-updates" label={t("Turn off the runner’s automatic updates")} checked={updates_off.get()} onchange={move |on| updates_off.set(on)} />
            <h2 class="section-heading">{ t("User and work folder") }</h2>
            if !shares.is_empty() { { notice("info", t("Other runners use this user"), tr!("{0} run as {1} too, so its profile, rootful Docker and outbound network change for all of them: use Edit access in the list of users. Or choose another user here.", shares.join(", "), current.user)) } }
            <ProfileField id="life-profile" standard={standard.get()} os={os.clone()} onchange={move |on: bool| {
                if !on && docker.get() == "rootful" {
                    docker.quiet("none".into());
                }
                standard.set(on);
            }} />
            <UserPicker id="life-user" legend={t("Run jobs as")} all={props.all.clone()} own={current.user.clone()} value={user.get()} policies={Policies { standard: standard.get(), outbound: outbound.get(), rootful: docker.get() == "rootful" }}
                placeholder={if own == current.user { String::new() } else { own.clone() }} onchange={move |value| user.set(value)} />
            <FolderInput id="life-workspace" label={t("Work folder (optional)")} value={workspace.get()} placeholder={format!("{}/work/{name}", props.host.base)}
                helper={t("Any folder outside home folders and system locations, including another drive. It becomes private to the runner user.")} onchange={move |value| workspace.set(value)} />
            <h2 class="section-heading">{ t("Folders, Docker, network and limits") }</h2>
            <Folders id="life" legend={t("Extra folders the runner can use")} value={folders.get()} onchange={move |value| folders.set(value)} />
            <DockerField id="life-docker" value={docker.get()} standard={standard.get()} host={props.host.clone()} onchange={move |value| docker.set(value)} />
            <OutboundField id="life-outbound" value={outbound.get()} os={os.clone()} open={docker.get() != "none" || standard.get()} onchange={move |value| outbound.set(value)} />
            <JobSettingsFields id="life" value={job_settings.get()} onchange={move |value| job_settings.set(value)} os={os.clone()} />
            if risky {
                <p class="helper">{ t("Saving restarts the service. New labels and the runner group apply on GitHub at once, also when the rest waits.") }</p>
                <JobChoice id="life-job" value={chosen.clone()} onchange={move |value| policy.set(value)} {can_wait} disabled={busy} cancel={t("Cancel a running job and save now")} />
                if registers { <p class="helper">{ t("This change registers the runner again, which can’t wait for a job.") }</p> }
            }
            <div class="toolbar">
                <Button size="sm" disabled={busy || invalid || (risky && chosen.is_empty())} onclick={reconfigure}>{ if reviewed { t("Review changes") } else { t("Save changes") } }</Button>
                if waiting.on() {
                    { loading(t("Waiting for the job to finish… Leaving this page stops waiting.")) }
                    <Button size="sm" kind="tertiary" onclick={move |_| stop.stop()}>{ t("Stop waiting") }</Button>
                }
            </div>
            <h2 class="section-heading">{ t("Clone") }</h2>
            <p>{ t("Sets up another runner with these settings under a name of your choice.") }</p>
            <TextInput id="life-clone" label={t("New runner name")} value={clone_name.get()} onchange={move |value: String| clone_name.set(value.trim().into())} />
            <UserPicker id="life-clone-user" legend={t("Run the clone’s jobs as")} all={props.all.clone()} value={clone_user.get()} policies={Policies::of(&current)} placeholder={if clone_name.get().is_empty() { String::new() } else { suggested(&os, &clone_name.get()) }} onchange={move |value| clone_user.set(value)} />
            <Button size="sm" kind="secondary" disabled={clone_name.get().is_empty() || clone_user.get().unnamed() || busy} onclick={clone}>{ t("Review clone") }</Button>
            if props.profile.is_empty() { <p class="helper">{ t("Without an account, the review asks for a registration token copied from GitHub.") }</p> }
            { setup.outcome() }
            if let Some(change) = plan.get() {
                <Dialog scrolling=true danger={risky && chosen == "cancel"} heading={tr!("Change {0}{1}", name, on_computer())} primary={t("Apply")} secondary={t("Back")}
                    disabled={change.registers && props.profile.is_empty() && token.get().trim().is_empty()} onclose={move |()| { token.quiet(String::new()); plan.set(None); }} onsubmit={let want = change.want.clone(); move |()| save(want.clone())}>
                    <div class="stack">
                        { plan_list(&change.review, t("What this changes")) }
                        if change.registers && props.profile.is_empty() {
                            <PasswordInput id="life-new-token" label={t("Registration token")} value={token.get()} onchange={move |value| token.set(value)}
                                helper={tr!("Copy it from {0} (New runner). It is used once and not saved.", change.want.target.settings_url())} />
                        }
                    </div>
                </Dialog>
            }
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
            op.run(t("Reading the runner folder…"), async move {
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
                    t("This runner is running a job; adopting it now cancels the job.")
                } else if found.checked {
                    ""
                } else {
                    t("No account is chosen: custom labels aren’t kept and GitHub isn’t asked whether the runner is idle.")
                };
                setup.preview(Review { title: tr!("Adopt {0}", request.name), request, busy: found.busy, warning, ..Review::default() }).await
            });
        }
    };
    html! {
        <section class="ops-panel" aria-labelledby="adopt-heading">
            <h2 id="adopt-heading" class="section-heading">{ t("Adopt a runner set up by hand") }</h2>
            <p>{ t("To reconfigure or clone a runner, open it in Runners and choose Settings.") }</p>
            <FolderInput id="life-adopt" label={t("Runner folder (absolute path)")} value={folder.get()} onchange={move |value| folder.set(value)} />
            <Select id="life-adopt-profile" label={t("Profile")} value={profile.get()} items={vec![choice("restricted", t("Restricted (no login, SSH or sudo)")), choice("standard", t("Standard"))]} onchange={move |value| profile.set(value)} />
            <UserPicker id="life-adopt-user" legend={t("Run its jobs as")} all={all.get()} value={user.get()} policies={Policies { standard: profile.get() == "standard", ..Policies::default() }} placeholder={t("ghr- and the runner’s name")} onchange={move |value| user.set(value)} />
            <Checkbox id="life-adopt-docker" label={t("Let jobs use rootless Docker")} checked={docker.get()} onchange={move |on| docker.set(on)} />
            <Button size="sm" kind="secondary" disabled={folder.get().trim().is_empty() || user.get().unnamed() || op.is_busy()} onclick={adopt}>{ t("Review adoption") }</Button>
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
