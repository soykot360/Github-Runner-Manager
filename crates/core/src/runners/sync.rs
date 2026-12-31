//! Keeps the copies of a runner like the runner itself. NAME-2, NAME-3 and so
//! on stand for the same runner, so a change of its settings reaches them too.
use super::change_user::{as_user, plan_on as plan_change_user_on};
use super::host::Host;
use super::ipc::{HelperRequest, HelperResult, call};
use super::record::{Record, list, load_record};
use super::rename::{copies_among, copies_of};
use super::request::{Request, ReviewItem};
use super::service::{answered, as_installed, changes_github, check_reconfigure, job_state, prepare_reconfigure, recorded};
use super::settings::{delete_left_registration, differences, leaves_registration, plan_edit_user_on, plan_reconfigure_on, registers_again, with_policies};
use super::shared::peers;
use super::{Progress, native};
use crate::githubapi::Client;
use crate::task;
use anyhow::{Context, Result, anyhow, bail};
use futures_util::future::try_join_all;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

/// A runner a change reaches: as it is, and as it is wanted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Synced {
    pub before: Record,
    pub want: Request,
}

/// The runners a change of settings reaches: the copies that differ from what
/// is wanted, then the runner itself. It comes last, so that a change that
/// stopped partway still finds the copies when it is made again. A copy keeps
/// its name and work folder, and a user of its own. It changes nothing.
pub fn synced(want: &Request) -> Result<Vec<Synced>> {
    let record = check_reconfigure(want)?;
    let have = &record.request;
    let changed = Record { request: want.clone(), ..record.clone() };
    let all = list();
    let mut copies = copies_among(&all, &record);
    for copy in copies_among(&all, &changed) {
        if !copies.contains(&copy) {
            copies.push(copy); // an earlier try got this far
        }
    }
    copies.retain(|copy| copy.owner == record.owner);
    let moves = want.user != have.user;
    // The first runner that moves makes the new user, the others join it.
    let mut create = want.create_user && !copies.iter().any(|copy| moves && copy.request.user == want.user);
    let mut reached = vec![];
    for copy in copies {
        let before = as_installed(copy.clone());
        let now = &before.request;
        let (user, create_user) = if moves && now.user == have.user { (want.user.clone(), std::mem::take(&mut create)) } else { (now.user.clone(), now.create_user) };
        let next = Request { name: now.name.clone(), workspace: now.workspace.clone(), adopt: now.adopt.clone(), replace: now.replace, user, create_user, ..want.clone() };
        if next != *now || !before.complete() {
            next.validate().with_context(|| next.name.clone())?;
            reached.push(Synced { before, want: next });
        }
    }
    let want = Request { create_user: if moves { create } else { want.create_user }, ..want.clone() };
    reached.push(Synced { before: record, want });
    Ok(reached)
}

/// What runners of one user must agree on.
fn policies(request: &Request) -> (bool, bool, &str) {
    (request.is_restricted(), request.docker && request.docker_rootful, &request.outbound)
}

/// The users whose runners all change here and must do so together, each with
/// its new policies. A user that other runners have too is refused later.
fn edited_users(all: &[Synced]) -> Result<Vec<Request>> {
    let mut edits: Vec<Request> = vec![];
    for Synced { before, want } in all {
        if want.user != before.request.user || policies(want) == policies(&before.request) || edits.iter().any(|to| to.user == want.user) {
            continue;
        }
        let peers = peers(before)?;
        if !peers.is_empty() && peers.iter().all(|peer| all.iter().any(|one| one.want.name == peer.request.name)) {
            edits.push(want.clone());
        }
    }
    Ok(edits)
}

/// The helper's part of a change, in order; tokens has one for each runner.
pub(super) fn sync_requests(all: &[Synced], tokens: &[String], force: bool) -> Result<Vec<HelperRequest>> {
    let edits = edited_users(all)?;
    let edit = |to: &Request| HelperRequest { request: Some(to.clone()), force, ..HelperRequest::new("edit-user", "") };
    let mut requests: Vec<_> = edits.iter().map(edit).collect();
    for (Synced { before, want }, token) in all.iter().zip(tokens) {
        let edited = edits.iter().any(|to| to.user == before.request.user);
        if !edited || with_policies(&before.request, want) != *want {
            requests.push(HelperRequest { request: Some(want.clone()), token: token.clone(), force, ..HelperRequest::new("reconfigure", &want.name) });
        }
    }
    Ok(requests)
}

/// Lists what a change of settings does to a runner and its copies, without
/// changing anything. It may block.
pub fn plan_sync(want: &Request) -> Result<Vec<ReviewItem>> {
    plan_sync_on(native::host(), want)
}

pub(super) fn plan_sync_on(host: &dyn Host, want: &Request) -> Result<Vec<ReviewItem>> {
    let all = synced(want)?;
    if all.len() == 1 {
        return plan_reconfigure_on(host, want);
    }
    let edits = edited_users(&all)?;
    let creates = all.iter().any(|one| one.want.create_user && one.want.user != one.before.request.user);
    let mut items: Vec<_> = all.iter().map(|one| ReviewItem { title: format!("Running job of {}", one.want.name), ..job_state(host, &one.before) }).collect();
    for to in &edits {
        items.extend(plan_edit_user_on(host, to)?.into_iter().filter(|item| !item.title.starts_with("Running job of ")));
    }
    let mut plans = vec![];
    for Synced { before, want } in &all {
        let have = &before.request;
        let mut next = want.clone();
        next.create_user |= creates && want.user != have.user; // nothing made the user yet
        if edits.iter().any(|to| to.user == have.user) {
            next = with_policies(&next, have); // the edit above changes these
        }
        let plan = if next == *have { vec![] } else { plan_reconfigure_on(host, &next).with_context(|| want.name.clone())? };
        plans.push(plan.into_iter().skip(1).collect::<Vec<_>>()); // the running job is listed above
    }
    let own = plans.pop().unwrap_or_default();
    let copies = all.iter().zip(plans).map(|(one, plan)| {
        let changes = differences(&one.want, &one.before.request);
        let risks: Vec<_> = plan.into_iter().map(|item| item.risk).filter(|risk| !risk.is_empty() && !own.iter().any(|item| item.risk == *risk)).collect();
        ReviewItem::new(&format!("Copy {}", one.want.name), if changes.is_empty() { "finishes its last change".into() } else { format!("changes too: {changes}") }).risk(risks.join(". "))
    });
    let copies: Vec<_> = copies.collect();
    items.extend(own);
    items.extend(copies);
    Ok(items)
}

/// Applies a change to the runners of this computer through the helper, under
/// one authorization. The first failure stops it. Each runner comes with the
/// token its new registration needs.
pub async fn sync_host(cancel: &CancellationToken, wanted: Vec<(Request, String)>, force: bool, progress: Progress<'_>) -> Result<Vec<Record>> {
    let (mut all, mut tokens) = (vec![], vec![]);
    for (want, token) in wanted {
        all.push(Synced { before: as_installed(load_record(&want.name)?), want });
        tokens.push(token);
    }
    run_together(cancel, sync_requests(&all, &tokens, force)?, progress).await?;
    all.iter().map(|one| load_record(&one.want.name)).collect()
}

/// Runs helper operations one after another until one fails.
pub(super) async fn run_together(cancel: &CancellationToken, mut requests: Vec<HelperRequest>, progress: Progress<'_>) -> Result<()> {
    if requests.len() == 1 {
        return recorded(call(cancel, requests.remove(0), progress).await?).map(drop);
    }
    let subject = |request: &HelperRequest| match &request.request {
        Some(to) if request.name.is_empty() => format!("the user {}", to.user),
        _ => request.name.clone(),
    };
    let names: Vec<_> = requests.iter().map(subject).collect();
    first_failure(&names, call(cancel, HelperRequest { batch: requests, stop: true, ..HelperRequest::new("batch", "") }, progress).await?)
}

/// Says which runner stopped a change and which ones it did not reach.
pub(super) fn first_failure(names: &[String], mut result: HelperResult) -> Result<()> {
    let Some(at) = result.results.iter().position(|one| !one.error.is_empty()) else {
        return answered(result).map(drop);
    };
    let rest = names[at + 1..].join(", ");
    let rest = if rest.is_empty() { String::new() } else { format!(", so {rest} stayed as before") };
    recorded(result.results.swap_remove(at)).map(drop).with_context(|| format!("{} was not changed completely{rest}; make the same change again to go on", names[at]))
}

/// Whether a change needs an account: for labels, a token or a registration it
/// leaves behind.
pub fn needs_github(all: &[Synced]) -> bool {
    all.iter().any(|Synced { before, want }| registers_again(before, want) || leaves_registration(before, want) || changes_github(before, want))
}

/// Changes a runner and its copies: what GitHub does first, then apply for the
/// computer they are on, then what is left on GitHub. Without a client, token
/// is the one pasted from GitHub; it registers several runners.
pub async fn sync<F: Future<Output = Result<Vec<Record>>>>(
    cancel: &CancellationToken, client: Option<&Client>, token: &str, all: Vec<Synced>, apply: impl FnOnce(Vec<(Request, String)>) -> F,
) -> Result<Record> {
    let prepared = match client {
        Some(client) => task::until(cancel, try_join_all(all.iter().map(|one| prepare_reconfigure(client, &one.before, &one.want)))).await?,
        None => {
            if all.iter().any(|Synced { before, want }| !registers_again(before, want) && !leaves_registration(before, want) && changes_github(before, want)) {
                bail!("changing labels or the group needs a connected account");
            }
            all.iter().map(|one| (if registers_again(&one.before, &one.want) { token.to_owned() } else { String::new() }, None)).collect()
        }
    };
    let (tokens, left): (Vec<_>, Vec<_>) = prepared.into_iter().unzip();
    let done = match apply(all.iter().map(|one| one.want.clone()).zip(tokens).collect()).await {
        Ok(done) => done,
        // Some may have moved already; the next try leaves those out, so nothing would delete their old registration.
        Err(e) => {
            let old: Vec<_> = all.iter().filter(|one| leaves_registration(&one.before, &one.want)).map(|one| one.before.request.name.as_str()).collect();
            let Some(first) = all.last().filter(|_| !old.is_empty()) else { return Err(e) };
            return Err(e.context(format!("delete these at {} if they stay offline there: {}", first.before.request.target.runners_url(), old.join(", "))));
        }
    };
    if done.len() != all.len() {
        bail!("not every runner was reported; look at the list of runners");
    }
    let (mut last, mut notes) = (Record::default(), vec![]);
    for ((Synced { before, want }, id), mut record) in all.iter().zip(left).zip(done) {
        if leaves_registration(before, want) {
            delete_left_registration(client.ok_or_else(|| anyhow!("no account is chosen")), before, id, &mut record).await;
        }
        notes.append(&mut record.left);
        last = record;
    }
    last.left = notes;
    Ok(last)
}

/// The change that moves a runner with copies to another user.
fn move_together(name: &str, user: &str, create: bool) -> Result<Option<Request>> {
    let record = as_installed(load_record(name)?);
    Ok((record.request.user != user && !copies_of(name)?.is_empty()).then(|| as_user(&record, user, create)))
}

/// Lists what moving a runner and its copies to another user changes, without
/// changing anything. It may block.
pub fn plan_change_user(name: &str, user: &str, create: bool) -> Result<Vec<ReviewItem>> {
    match move_together(name, user, create)? {
        Some(want) => plan_sync(&want),
        None => plan_change_user_on(native::host(), name, user, create),
    }
}

/// Moves a runner of this computer and its copies to another user through the
/// helper.
pub async fn change_user_host(cancel: &CancellationToken, name: &str, user: &str, create: bool, force: bool, progress: Progress<'_>) -> Result<Record> {
    if let Some(want) = move_together(name, user, create)? {
        let wanted = synced(&want)?.into_iter().map(|one| (one.want, String::new())).collect();
        return sync_host(cancel, wanted, force, progress).await?.pop().context("no runner was changed");
    }
    let to = Request { name: name.into(), user: user.into(), create_user: create, ..Request::default() };
    recorded(call(cancel, HelperRequest { request: Some(to), force, ..HelperRequest::new("change-user", name) }, progress).await?)
}
