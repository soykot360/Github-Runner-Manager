//! GitHub has no way to rename a runner, so a rename registers it again under
//! the new name. Its files, work folder, user and access stay as they are.
//! Taking several jobs at the same time builds on it: GitHub gives a runner
//! one job at a time, so more jobs need copies.
use super::adopt::remove_registration;
use super::host::Host;
use super::ipc::{HelperRequest, call};
use super::lifecycle::{clone_request, rename_settled, settle_version};
use super::paths::{dir, gone, join};
use super::process::tail;
use super::record::*;
use super::request::{Request, ReviewItem, default_workspace, first_set, install_dir, own_label, service_name};
use super::service::{account_token, find_remote, job_state, plan_removal, recorded};
use super::setup::{RemoveOptions, apply_all, guard_job, redact, starts_at_boot};
use super::shared::peers;
use super::toolchains::{load_tool_state, save_state};
use super::{Progress, native, note};
use crate::errors::join as join_errors;
use crate::githubapi::Client;
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tokio_util::sync::CancellationToken;

/// A runner's settings under a new name, or why it cannot have that name. It
/// changes nothing. With tokens pasted from GitHub, the labels and group are
/// the ones saved here.
pub fn renamed_request(record: &Record, to: &str) -> Result<Request> {
    let name = &record.request.name;
    let mut want = Request { name: to.into(), ..record.request.clone() };
    if record.registered {
        want.adopt.clear(); // taken over already; the new registration is its own
    }
    if name.eq_ignore_ascii_case(to) {
        bail!("choose a name that differs in more than upper and lower case");
    }
    if record.removal() != Removal::Never {
        bail!("{name} was removed; set it up again under the new name");
    }
    if !want.adopt.is_empty() {
        bail!("finish adopting {name} before renaming it");
    }
    want.labels = relabelled(want.labels, name, to);
    join_errors([want.validate(), want.target.supported()])?;
    Ok(want)
}

/// The label that is the runner's own name follows the name. It stays when the
/// runner only gets a number, because its copies carry that label too.
fn relabelled(labels: Vec<String>, name: &str, to: &str) -> Vec<String> {
    let new = own_label(to);
    if new.is_empty() || to.strip_suffix("-1") == Some(name) || labels.iter().any(|label| label.eq_ignore_ascii_case(new)) {
        return labels;
    }
    labels.into_iter().map(|label| if label.eq_ignore_ascii_case(name) { new.to_owned() } else { label }).collect()
}

fn name_free(name: &str) -> Result<()> {
    if load_record(name).is_err_and(|e| is_missing(&e)) { Ok(()) } else { bail!("a runner named {name} is already managed here") }
}

/// Lists what a rename changes, without changing anything. It may block.
pub fn plan_rename(name: &str, to: &str) -> Result<Vec<ReviewItem>> {
    let record = load_record(name)?;
    let want = renamed_request(&record, to)?;
    name_free(to)?;
    let github = if want.jit {
        "Nothing is registered now; the next job registers under the new name".to_owned()
    } else {
        format!("Registers {to} at {} and removes {name} there. GitHub gives it a new runner ID; earlier jobs keep the old name", want.target.url())
    };
    let mut files = format!("{} becomes {}", install_dir(name), install_dir(to));
    if want.workspace.is_empty() {
        files += &format!("; the work folder becomes {} with everything in it", default_workspace(to));
    }
    Ok(vec![
        job_state(native::host(), &record),
        ReviewItem::new("GitHub", github),
        ReviewItem::new("Service", format!("{} is replaced by {}", service_name(name), service_name(to))),
        ReviewItem::new("Folders", files),
        ReviewItem::new("User and access", format!("{} stays, with its folders, Docker access and tools", want.user)),
        if want.labels == record.request.labels {
            ReviewItem::new("Labels", "Stay as they are")
        } else {
            ReviewItem::new("Labels", format!("{name} becomes {to}; the others stay")).risk(format!("Workflows with runs-on: {name} no longer find this runner until you change them"))
        },
    ])
}

/// What a rename needs from GitHub.
#[derive(Clone, Default)]
pub struct PreparedRename {
    pub request: Request,
    /// The registration token; empty for a JIT runner.
    pub registration: String,
    /// The removal token of the old name.
    pub removal: String,
}

/// Does the GitHub part of a rename with an account: it reads the labels and
/// group the runner has there now, which may have changed since setup, and
/// requests the two tokens. force goes on without what GitHub refuses about
/// the old registration. record may come from another computer.
pub async fn prepare_rename(client: &Client, record: &Record, to: &str, force: bool) -> Result<PreparedRename> {
    let mut prepared = PreparedRename { request: renamed_request(record, to)?, ..PreparedRename::default() };
    let target = prepared.request.target.clone();
    if prepared.request.jit {
        return Ok(prepared);
    }
    if record.registered {
        match read_from_github(client, record, &prepared.request).await {
            Ok(request) => prepared.request = request,
            Err(e) if !force => return Err(e),
            Err(_) => {}
        }
        match account_token(client.clone(), target.clone(), true)().await {
            Ok(token) => prepared.removal = token,
            Err(e) if !force => return Err(e),
            Err(_) => {}
        }
    }
    prepared.registration = account_token(client.clone(), target, false)().await?;
    Ok(prepared)
}

async fn read_from_github(client: &Client, record: &Record, want: &Request) -> Result<Request> {
    let target = &want.target;
    let found = find_remote(client, target, &record.request.name).await?;
    let mut now = want.clone();
    now.labels = relabelled(found.labels.into_iter().filter(|l| l.kind == "custom").map(|l| l.name).collect(), &record.request.name, &want.name);
    if target.scope == "org" && found.group_id != 0 {
        let groups = client.runner_groups(&target.scope, &target.name).await?;
        if let Some(group) = groups.into_iter().find(|g| g.id == found.group_id) {
            now.group = if group.default { String::new() } else { group.name };
        }
    }
    Ok(if now.validate().is_ok() { now } else { want.clone() }) // otherwise keep the settings saved here
}

/// Applies a prepared rename on this computer through the helper.
pub async fn rename_host(cancel: &CancellationToken, name: &str, prepared: PreparedRename, force: bool, progress: Progress<'_>) -> Result<Record> {
    let remove = Some(RemoveOptions { token: prepared.removal, ..RemoveOptions::default() });
    let request = HelperRequest { request: Some(prepared.request), token: prepared.registration, remove, force, ..HelperRequest::new("rename", name) };
    recorded(call(cancel, request, progress).await?)
}

/// Gives a runner a new name. Until its files move, a failure leaves it under
/// the old name; after that it is an unfinished setup under the new one, which
/// the usual retry finishes. force cancels a running job and goes on when
/// GitHub does not remove the old registration.
pub fn rename(
    cancel: &CancellationToken,
    host: &dyn Host,
    name: &str,
    want: &Request,
    registration: &str,
    removal: &str,
    owner: i64,
    force: bool,
    progress: Progress,
) -> Result<Record> {
    let want = Request { replace: false, ..want.clone() }; // only for one setup, never saved
    let to = want.name.as_str();
    if name.eq_ignore_ascii_case(to) {
        // The two locks would be the same file on some systems.
        bail!("choose a name that differs in more than upper and lower case");
    }
    let _old = lock_runner(name)?;
    let _new = lock_runner(to)?;
    let _host = lock_host(cancel)?;
    settle_rename(name)?;
    let mut record = load_record(name)?;
    record.check_owner(owner)?;
    let mut allowed = renamed_request(&record, to)?;
    name_free(to)?;
    (allowed.labels, allowed.group) = (want.labels.clone(), want.group.clone());
    want.validate()?;
    if !allowed.same_settings(&want) {
        bail!("a rename changes only the name, labels and group");
    }
    if !want.jit && registration.is_empty() {
        bail!("renaming registers the runner again: it needs a registration token or a connected account");
    }
    if record.registered && removal.is_empty() && !force {
        bail!("renaming removes the old name from GitHub: it needs a removal token or a connected account");
    }
    let (moves, workspace) = rename_moves(&record, to);
    if let Some((_, taken)) = moves.iter().find(|(_, to)| !gone(to)) {
        bail!("{taken} already exists; choose another name, or delete that folder if nothing uses it");
    }
    peers(&record)?; // checked before the service stops
    let user = record.request.user.clone();
    let account = host.lookup_user(&user)?.with_context(|| format!("user {user} no longer exists"))?;
    guard_job(host, &record, force, "renaming registers it again")?;
    let service = service_name(name);
    let before = host.service_state(&service)?;
    record.request.start_at_boot = starts_at_boot(&record.request, &before);
    let want = Request { start_at_boot: record.request.start_at_boot, ..want.clone() };
    let stopped = before.installed && !before.running; // also a JIT runner, which starts for each job
    let reinstall = |record: &Record| if before.installed { host.install_service(record, &account) } else { Ok(()) };

    note(progress, "rename", format!("Stopping {name}"));
    host.remove_service(&service)?;
    match settle_version(&install_dir(name)) {
        Ok(Some(version)) => record.version = version,
        Ok(None) => {}
        Err(e) => return join_errors([Err(e), reinstall(&record)]).and(Ok(record)),
    }
    if record.registered {
        note(progress, "rename", format!("Removing {name} from GitHub"));
        let removed = if removal.is_empty() {
            Err("no removal token".to_owned())
        } else {
            let env = [format!("ACTIONS_RUNNER_INPUT_TOKEN={removal}")];
            host.run_as(cancel, &account, &install_dir(name), &env, native::CONFIG_COMMAND, &["remove"]).map_err(|e| tail(&redact(&e.output, removal), 6))
        };
        if let Err(cause) = removed {
            if !force || cancel.is_cancelled() {
                let stop = if stopped { host.control_service(&service, "stop") } else { Ok(()) };
                let refused = anyhow!("GitHub did not remove the old name: {cause}");
                return join_errors([Err(refused), reinstall(&record).and(stop)]).and(Ok(record));
            }
            note(progress, "rename", format!("{name} stays listed on GitHub as offline until you delete it there"));
        }
        remove_registration(name);
    }
    // From here on the old name is an unfinished setup until the new one is saved.
    (record.registered, record.installed, record.renaming_to) = (false, false, to.to_owned());
    for step in [REGISTER, SERVICE, VERIFY] {
        record.step(step).status = PENDING.into();
    }
    if let Err(e) = record.save() {
        return finished(record, Err(e));
    }
    let mut next = Record {
        request: want.clone(),
        workspace,
        steps: vec![],
        renaming_to: String::new(),
        user_for: first_set(&record.user_for, name).to_owned(),
        ..record.clone()
    };
    for grant in next.grants.iter_mut().filter(|g| g.access == WORKSPACE) {
        grant.path.clone_from(&next.workspace);
    }
    note(progress, "rename", format!("Moving its files to {}", install_dir(to)));
    let mut moved = vec![];
    let mut result = Ok(());
    for (from, to) in moves.iter().filter(|(from, _)| !gone(from)) {
        // One that is missing was not created: setup stopped before that.
        result = rename_settled(from, to);
        if result.is_err() {
            break;
        }
        moved.push((from, to));
    }
    if let Err(e) = result.and_then(|()| next.save()) {
        let back = moved.into_iter().rev().map(|(from, to)| Ok(fs_err::rename(to, from)?));
        return finished(record, join_errors([Err(e)].into_iter().chain(back)));
    }
    let result = join_errors([record.delete(), rename_tools(name, to)]).and_then(|()| apply_all(cancel, host, &mut next, registration, progress)).and_then(|()| {
        if stopped && !want.jit { host.control_service(&service_name(to), "stop") } else { Ok(()) } // as it was
    });
    // The Desktop reads "is now named".
    let result = result.map_err(|e| anyhow!("{name} is now named {to}, but its setup did not finish: {e:#}"));
    finished(next, result)
}

/// The folders a rename moves, and the new work folder.
pub(super) fn rename_moves(record: &Record, to: &str) -> (Vec<(String, String)>, String) {
    let mut moves = vec![(install_dir(&record.request.name), install_dir(to))];
    let mut workspace = record.workspace.clone();
    if !workspace.is_empty() && record.request.workspace.is_empty() {
        workspace = join(&dir(&workspace), to);
        moves.push((record.workspace.clone(), workspace.clone()));
    }
    (moves, workspace)
}

/// Cleans up after a rename cut off while it moved the folders, for example by
/// a power failure: it moves them back, or drops the old record when the new
/// one was already saved.
pub(super) fn settle_rename(name: &str) -> Result<()> {
    let Some(mut record) = load_record(name).ok().filter(|r| !r.renaming_to.is_empty()) else {
        return Ok(()); // the caller reports a missing or damaged record
    };
    let to = std::mem::take(&mut record.renaming_to);
    if find_record(&to)?.is_some() {
        join_errors([record.delete(), rename_tools(name, &to)])?;
        bail!("{name} is now named {to}, but its setup did not finish: finish it under that name");
    }
    for (from, to) in rename_moves(&record, &to).0.iter().rev() {
        if gone(from) && !gone(to) {
            fs_err::rename(to, from)?;
        }
    }
    record.save()
}

/// Moves the runner's toolchains and pins to its new name.
fn rename_tools(name: &str, to: &str) -> Result<()> {
    let mut state = load_tool_state()?;
    let attached = state.attached.iter_mut().map(|t| &mut t.runner);
    let others = state.pins.iter_mut().map(|p| &mut p.runner).chain(state.history.iter_mut().map(|e| &mut e.runner));
    let mut changed = false;
    for runner in attached.chain(others).filter(|r| *r == name) {
        to.clone_into(runner);
        changed = true;
    }
    if changed { save_state(&mut state) } else { Ok(()) }
}

/// The most jobs at the same time that one runner's copies may take.
pub const MAX_JOBS: usize = 16;

/// What changes a runner to take a number of jobs at the same time. GitHub
/// gives a runner one job at a time, so more jobs need copies: NAME-1 is the
/// runner itself, NAME-2, NAME-3 and so on are its copies.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScalePlan {
    /// Copies to set up.
    pub add: Vec<Request>,
    /// Copies to remove, highest number first.
    pub remove: Vec<String>,
    /// The numbered name for the runner itself.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rename: String,
}

/// Works out the copies to add or remove, changing nothing. It may block.
pub fn plan_scale(name: &str, jobs: usize) -> Result<ScalePlan> {
    if !(1..=MAX_JOBS).contains(&jobs) {
        bail!("choose from 1 to {MAX_JOBS} jobs at the same time");
    }
    let record = load_record(name)?;
    if record.request.jit {
        bail!("a just-in-time runner takes one job at a time; clone it to serve more");
    }
    if record.removal() != Removal::Never {
        bail!("{name} was removed");
    }
    let all = list();
    let alike = |r: &Record| r.removal() == Removal::Never && same_jobs(r, &record);
    let (first, number) = numbered(name);
    if number > 1
        && let Some(original) = all.iter().map(|r| (&r.request.name, r)).find(|(n, r)| {
            let (base, number) = numbered(n);
            *n != name && base == first && number < 2 && alike(r)
        })
    {
        bail!("{name} is a copy of {}; change the number of jobs there", original.0);
    }
    let taken: HashSet<_> = all.iter().map(|r| r.request.name.to_lowercase()).collect();
    let base = name.strip_suffix("-1").unwrap_or(name);
    let copies = copies_among(&all, &record);
    let kept = copies.len().min(jobs - 1);
    let mut plan = ScalePlan {
        // An earlier attempt that stopped partway is finished.
        add: copies[..kept].iter().filter(|r| !r.complete()).map(|r| r.request.clone()).collect(),
        remove: copies[kept..].iter().rev().map(|r| r.request.name.clone()).collect(),
        rename: String::new(),
    };
    let free = (2..).map(|i| format!("{base}-{i}")).filter(|n| !taken.contains(&n.to_lowercase()));
    for copy in free.take(jobs - 1 - kept) {
        // Copies of one runner run under its user, so together they look like the one runner they stand for.
        let copied = clone_request(name, &copy)?;
        plan.add.push(Request { user: record.request.user.clone(), create_user: false, ..copied });
    }
    let numbered_name = format!("{base}-1");
    // A name too long for a number stays.
    if jobs > 1 && name == base && !taken.contains(&numbered_name.to_lowercase()) && renamed_request(&record, &numbered_name).is_ok() {
        plan.rename = numbered_name;
    }
    Ok(plan)
}

/// The copies of a runner by number: NAME-2, NAME-3 and so on that take the same jobs.
pub(super) fn copies_among<'a>(all: &'a [Record], record: &Record) -> Vec<&'a Record> {
    let name = &record.request.name;
    let base = name.strip_suffix("-1").unwrap_or(name);
    let alike = all.iter().filter(|r| r.removal() == Removal::Never && same_jobs(r, record));
    let mut copies: Vec<_> = alike.map(|r| (numbered(&r.request.name), r)).filter(|((b, n), _)| *b == base && *n > 1).collect();
    copies.sort_by_key(|((_, number), _)| *number);
    copies.into_iter().map(|(_, r)| r).collect()
}

/// Whether a runner has copies among these.
pub fn has_copies(all: &[Record], record: &Record) -> bool {
    !copies_among(all, record).is_empty()
}

pub(super) fn copies_of(name: &str) -> Result<Vec<Record>> {
    Ok(copies_among(&list(), &load_record(name)?).into_iter().cloned().collect())
}

impl ScalePlan {
    /// What the plan does to name, for people. It may block.
    pub fn review(&self, name: &str) -> Result<Vec<ReviewItem>> {
        let (mut items, mut jobs) = (vec![], vec![]);
        let mut running = |runner: &str, plan: Vec<ReviewItem>| {
            // The running-job check comes first.
            if let Some(job) = plan.into_iter().next().filter(|j| !j.risk.is_empty()) {
                jobs.push(ReviewItem { detail: format!("{runner}: {}", job.detail), ..job });
            }
        };
        if !self.add.is_empty() {
            let added: Vec<_> = self.add.iter().map(|r| format!("{} (user {})", r.name, r.user)).collect();
            items.push(ReviewItem::new("Add", format!("{}, with the settings of {name} and a work folder each", added.join(", "))));
        }
        for copy in &self.remove {
            running(copy, plan_removal(copy, &remove_copy(&load_record(copy)?, false))?);
        }
        if !self.remove.is_empty() {
            let detail = format!("{}, from GitHub too, with their work folders and the users setup created for them", self.remove.join(", "));
            items.push(ReviewItem::new("Remove", detail));
        }
        if !self.rename.is_empty() {
            running(name, plan_rename(name, &self.rename)?);
            items.push(ReviewItem::new("Rename", format!("{name} becomes {}, registered again under that name", self.rename)));
        }
        if items.is_empty() {
            items.push(ReviewItem::new("No change", format!("{name} already takes that many jobs")));
        }
        jobs.append(&mut items);
        Ok(jobs)
    }
}

/// How lowering the number of jobs removes one copy.
pub fn remove_copy(record: &Record, force: bool) -> RemoveOptions {
    RemoveOptions { unregister: record.registered, delete_workspace: true, delete_user: record.request.create_user, force, ..RemoveOptions::default() }
}

/// Splits NAME-3 into NAME and 3; a name without a number is its own base with
/// number 0.
fn numbered(name: &str) -> (&str, usize) {
    match name.rsplit_once('-') {
        Some((base, digits)) if !base.is_empty() && digits.starts_with(|c| matches!(c, '1'..='9')) => digits.parse().map_or((name, 0), |n| (base, n)),
        _ => (name, 0),
    }
}

/// Whether two runners take the same jobs: same target, group and labels.
fn same_jobs(a: &Record, b: &Record) -> bool {
    let labels = |r: &Record| {
        let mut labels = r.request.labels.clone();
        labels.sort();
        labels
    };
    a.request.target == b.request.target && a.request.group == b.request.group && labels(a) == labels(b)
}
