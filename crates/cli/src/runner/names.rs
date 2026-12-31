//! Changes that register runners again: another name, another number of jobs,
//! or the same runner after GitHub forgot it.
use super::Secret;
use crate::shared::{blocking, read_token};
use crate::tree::{Args, Call, Cmd, cmd};
use crate::{incomplete, invalid, stopped};
use anyhow::{Context, Result, anyhow};
use ghrunner_core::githubapi::Client;
use ghrunner_core::runners::{self, MAX_JOBS, PreparedRename, Record, RemoveOptions, Target, TokenSource, static_token};
use serde_json::json;

/// What a change that registers and removes runners needs: an account, or the
/// two one-hour tokens from GitHub.
#[derive(Default)]
pub struct Credentials {
    client: Option<Client>,
    registration: Secret,
    removal: Secret,
}

impl Credentials {
    pub fn removal(removal: Secret) -> Credentials {
        Credentials { removal, ..Credentials::default() }
    }

    pub fn source(&self, target: &Target, removal: bool) -> TokenSource<'static> {
        match &self.client {
            Some(client) => runners::account_token(client.clone(), target.clone(), removal),
            None => static_token(if removal { &self.removal } else { &self.registration }.to_string()),
        }
    }

    async fn read(c: &Call, target: &Target, registration: bool, removal: bool) -> Result<Credentials> {
        let mut read = Credentials::default();
        if !registration && !removal {
            return Ok(read);
        }
        if c.on("tokens-stdin") {
            const HOW: &str = "--tokens-stdin reads the tokens this change needs, one per line, the registration token first";
            for (_, token) in [(registration, &mut read.registration), (removal, &mut read.removal)].into_iter().filter(|(needed, _)| *needed) {
                *token = read_token(c.io.line(&c.cancel).await?.as_bytes()).context(HOW).map_err(invalid)?;
            }
            return Ok(read);
        }
        if !c.io.terminal() || c.has_account().await {
            read.client = Some(c.client(&target.host).await?);
            return Ok(read);
        }
        if registration {
            registration_page(c, target);
            read.registration = c.secret("Registration token", false).await?;
        }
        if removal {
            removal_page(c, target);
            read.removal = c.secret("Removal token", false).await?;
        }
        Ok(read)
    }
}

pub fn registration_page(c: &Call, target: &Target) {
    c.io.say(&format!("Open {}, choose this OS, and copy the value after --token.", target.settings_url()));
}

pub fn removal_page(c: &Call, target: &Target) {
    c.io.say(&format!("Open {}, choose Remove on the runner, and copy its removal token.", target.runners_url()));
}

async fn rename_with(c: &Call, credentials: &Credentials, name: &str, to: &str) -> Result<Record> {
    let (record, force) = (runners::load_record(name).map_err(invalid)?, c.on("force"));
    let prepared = match &credentials.client {
        Some(client) => c.until(runners::prepare_rename(client, &record, to, force)).await?,
        None => PreparedRename { request: runners::renamed_request(&record, to)?, registration: credentials.registration.to_string(), removal: credentials.removal.to_string() },
    };
    runners::rename_host(&c.cancel, name, prepared, force, &c.steps()).await.map_err(|e| {
        match e.downcast_ref::<runners::Incomplete>() {
            // The same command would no longer find it.
            Some(left) if left.record.request.name == to => stopped(e, &format!("Choose Finish setup for {to} in ghrunner manager or the Desktop, or remove it")),
            _ => incomplete(e),
        }
    })
}

const TOKENS: &str = "Read the tokens this needs from standard input instead of using an account: one per line, a registration token (to add or rename) before a removal token (to remove or rename)";

pub fn rename() -> Cmd {
    cmd("rename NAME NEW", "Give a runner a new name, here and on GitHub", Args::Exactly(2), async |c: &Call| {
        let (name, to) = (c.args[0].clone(), c.args[1].clone());
        let planned = (name.clone(), to.clone());
        let plan = blocking(move || runners::plan_rename(&planned.0, &planned.1)).await.map_err(invalid)?;
        if c.on("dry-run") {
            return c.review(Ok(plan));
        }
        let record = runners::load_record(&name).map_err(invalid)?;
        c.agreed(&format!("Rename {name} to {to}?")).await?;
        let credentials = Credentials::read(c, &record.request.target, !record.request.jit, record.registered).await?;
        c.io.output(&rename_with(c, &credentials, &name, &to).await?)
    })
    .long(
        "GitHub cannot rename a runner, so this registers it again under the new name
and removes the old one. Its files, work folder, user, folder and Docker
access and toolchains stay. Its service restarts, so a running job is
protected: wait for it, or pass --force to cancel it. --force also goes on
when GitHub does not remove the old registration.",
    )
    .example("ghrunner runner rename build web-build --dry-run\nghrunner runner rename build web-build --yes")
    .flag("force", "Rename even if a job is running (it is cancelled) or GitHub does not remove the old name")
    .flag("tokens-stdin", TOKENS)
    .flag("dry-run", "Show what would change, without changing anything or requesting a token")
    .yes("Rename without asking")
}

pub fn scale() -> Cmd {
    cmd("scale NAME JOBS", "Set how many jobs a runner takes at the same time, by adding or removing copies", Args::Exactly(2), run_scale)
        .long(
            "A GitHub runner takes one job at a time, so more jobs need more runners. This
adds copies of NAME with the same settings and user, each with its own work folder, or
removes the highest-numbered copies with their work folders and the users
setup created for them. The copies are NAME-2, NAME-3 and so on, and NAME
itself becomes NAME-1; --keep-name leaves it as it is. A copy that is running a
job is not removed unless you pass --force, which cancels the job.",
        )
        .example("ghrunner runner scale build 4 --dry-run   # build-1, build-2, build-3, build-4\nghrunner runner scale build-1 2 --yes")
        .flag("keep-name", "Leave the runner's own name as it is instead of adding -1")
        .flag("force", "Cancel running jobs, and remove copies even when a step fails")
        .flag("tokens-stdin", TOKENS)
        .flag("dry-run", "Show the runners it would add, remove and rename, without changing anything")
        .yes("Apply without asking")
}

async fn run_scale(c: &Call) -> Result<()> {
    let mut name = c.args[0].clone();
    let jobs = c.args[1].parse::<i64>().map_err(|_| invalid(anyhow!("JOBS is a number from 1 to {MAX_JOBS}")))?;
    let mut plan = runners::plan_scale(&name, usize::try_from(jobs).unwrap_or(0)).map_err(invalid)?;
    if c.on("keep-name") {
        plan.rename.clear();
    }
    if c.on("dry-run") {
        return c.review(blocking(move || plan.review(&name)).await);
    }
    let target = runners::load_record(&name).map_err(invalid)?.request.target;
    c.agreed(&format!("Set {name} to {jobs} jobs at the same time?")).await?;
    let renames = !plan.rename.is_empty();
    let credentials = Credentials::read(c, &target, !plan.add.is_empty() || renames, !plan.remove.is_empty() || renames).await?;
    let steps = c.steps();
    let kept = |at: &str| format!("stopped at {at}; changes made before it are kept");
    for request in &plan.add {
        let added = runners::add(&c.cancel, request, credentials.source(&request.target, false), &steps).await;
        added.with_context(|| kept(&request.name)).map_err(incomplete)?;
    }
    for copy in &plan.remove {
        remove_copy(c, &credentials, copy).await.with_context(|| kept(copy)).map_err(incomplete)?;
    }
    if renames {
        rename_with(c, &credentials, &name, &plan.rename).await.with_context(|| format!("the copies are changed, but {name} was not renamed"))?;
        name = plan.rename;
    }
    let added: Vec<_> = plan.add.iter().map(|r| &r.name).collect();
    c.io.output(&json!({"added": added, "jobs": jobs, "removed": plan.remove, "runner": name}))
}

async fn remove_copy(c: &Call, credentials: &Credentials, name: &str) -> Result<()> {
    let record = runners::load_record(name)?;
    let options = runners::remove_copy(&record, c.on("force"));
    let source = credentials.source(&record.request.target, true);
    let mut record = runners::uninstall(&c.cancel, name, options.clone(), Some(source), &c.steps()).await?;
    left_over(c, credentials.client.as_ref(), &mut record, &options).await;
    Ok(())
}

/// Finishes a forced removal with the account and names what stays.
pub async fn left_over(c: &Call, client: Option<&Client>, record: &mut Record, options: &RemoveOptions) {
    if let Some(client) = client.filter(|_| options.unregister && record.registered && !record.left.is_empty())
        && let Err(e) = c.until(runners::delete_left_over(client, record)).await
    {
        record.left.push(format!("GitHub: {e:#}"));
    }
    for left in &record.left {
        c.io.say(&format!("[left behind] {left}"));
    }
}

pub fn register() -> Cmd {
    cmd("register NAME", "Register a runner again that GitHub no longer has", Args::Exactly(1), async |c: &Call| {
        let name = c.args[0].clone();
        let planned = name.clone();
        let plan = blocking(move || runners::plan_register(&planned)).await.map_err(invalid)?;
        if c.on("dry-run") {
            return c.review(Ok(plan));
        }
        let target = runners::load_record(&name).map_err(invalid)?.request.target;
        c.agreed(&format!("Register {name} again?")).await?;
        let token = c.until(Credentials::read(c, &target, true, false).await?.source(&target, false)()).await?;
        c.io.output(&runners::register_host(&c.cancel, &name, token, c.on("force"), &c.steps()).await.map_err(incomplete)?)
    })
    .long(
        "GitHub deletes a runner that stays offline for long, and a repository or
organization administrator can delete one at any time. This registers the
runner again under its name and starts it. Its files, work folder, user,
access and settings stay.",
    )
    .example("ghrunner runner register build --dry-run\nghrunner runner register build --yes")
    .flag("force", "Go ahead even if a job is running or its state is unknown; a running job is cancelled")
    .flag("tokens-stdin", "Read the registration token from standard input instead of using an account")
    .flag("dry-run", "Show what would change, without changing anything or requesting a token")
    .yes("Register without asking")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::Io;
    use std::sync::Arc;

    #[tokio::test]
    async fn tokens_come_one_per_line() {
        let read = async |input: &str, registration, removal| {
            let io = Io::new(Some(input.into()), std::io::sink(), std::io::sink());
            let call = Call::for_test(rename(), &["r1", "web", "--tokens-stdin"], Arc::new(io));
            Credentials::read(&call, &Target::default(), registration, removal).await.map(|c| (c.registration.to_string(), c.removal.to_string()))
        };
        assert_eq!(read("REG\nRM\n", true, true).await.unwrap(), ("REG".into(), "RM".into()));
        assert_eq!(read("RM", false, true).await.unwrap(), (String::new(), "RM".into()));
        assert!(read("REG\n", true, true).await.is_err());
    }
}
