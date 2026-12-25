//! What GitHub knows: repositories, organizations, runners, groups and
//! workflow runs.
use crate::invalid;
use crate::shared::number;
use crate::tree::{Args, Call, Cmd, cmd, group};
use anyhow::{Result, anyhow};
use ghrunner_core::githubapi::{Client, runner_endpoint};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn list_all(name: &str, short: &str, list: impl AsyncFn(&Client) -> Result<Vec<Value>> + 'static) -> Cmd {
    cmd(name, short, Args::None, async move |c: &Call| c.io.output(&c.within(30, async { list(&c.client("github.com").await?).await }).await?))
}

pub fn runners() -> Cmd {
    cmd("runners SCOPE TARGET", "List repository or organization runners", Args::Exactly(2), async |c: &Call| {
        let endpoint = runner_endpoint(&c.args[0], &c.args[1])?;
        c.io.output(&c.within(30, async { c.client("github.com").await?.list(&endpoint, true).await }).await?)
    })
}

/// Runs an action on GitHub alone, with a github.com account.
pub async fn on_github<T: Serialize>(c: &Call, scope: &str, target: &str, action: impl AsyncFnOnce(Client) -> Result<T>) -> Result<()> {
    runner_endpoint(scope, target).map_err(invalid)?;
    c.io.output(&c.within(60, async { action(c.client("github.com").await?).await }).await?)
}

pub fn groups() -> Cmd {
    let member = |usage: &str, short: &str, member: bool| {
        cmd(usage, short, Args::Exactly(4), async move |c: &Call| {
            const NUMBERS: &str = "GROUP_ID and RUNNER_ID are numbers; see ghrunner groups list and ghrunner runners";
            let (group, runner) = (number(&c.args[2], NUMBERS)?, number(&c.args[3], NUMBERS)?);
            on_github(c, &c.args[0], &c.args[1], async |client| {
                client.set_group_membership(&c.args[0], &c.args[1], group, runner, member).await?;
                Ok(json!({"group": group, "member": member, "runner": runner}))
            })
            .await
        })
    };
    let repository = |usage: &str, short: &str, allowed: bool| {
        cmd(usage, short, Args::Exactly(3), async move |c: &Call| {
            let group = number(&c.args[1], "GROUP_ID is a number; see ghrunner groups list")?;
            on_github(c, "org", &c.args[0], async |client| {
                client.set_group_repository(&c.args[0], group, &c.args[2], allowed).await?;
                Ok(json!({"allowed": allowed, "group": group, "repository": c.args[2]}))
            })
            .await
        })
    };
    group(
        "groups",
        "List runner groups and manage their runners and repositories",
        vec![
            cmd("list SCOPE TARGET", "List runner groups in an organization", Args::Exactly(2), async |c: &Call| {
                c.io.output(&c.within(30, async { c.client("github.com").await?.runner_groups(&c.args[0], &c.args[1]).await }).await?)
            }),
            member("add-runner SCOPE TARGET GROUP_ID RUNNER_ID", "Move a runner into a runner group", true),
            member("remove-runner SCOPE TARGET GROUP_ID RUNNER_ID", "Return a runner to the default group", false),
            repository("allow-repo ORG GROUP_ID OWNER/REPO", "Let a repository use a group with selected-repository access", true),
            repository("deny-repo ORG GROUP_ID OWNER/REPO", "Stop a repository from using a group", false),
        ],
    )
}

pub fn workflow() -> Cmd {
    let change = |name: &'static str, short: &str, change: fn(&Call) -> Change| {
        cmd(&format!("{name} OWNER/REPO RUN_ID"), short, Args::Exactly(2), async move |c: &Call| {
            let id = number(&c.args[1], "RUN_ID is a number")?;
            c.until(async {
                let client = c.client("github.com").await?;
                match change(c) {
                    Change::Cancel => client.cancel_run(&c.args[0], id).await,
                    Change::Rerun { failed } => client.rerun_run(&c.args[0], id, failed).await,
                }
            })
            .await?;
            c.io.output(&json!({"repository": c.args[0], "result": name, "run": c.args[1]}))
        })
    };
    group(
        "workflow",
        "List, dispatch, cancel and re-run workflow runs",
        vec![
            cmd("runs OWNER/REPO", "List recent workflow runs", Args::Exactly(1), async |c: &Call| {
                let runs = async { c.client("github.com").await?.workflow_runs(&c.args[0], &c.text("status"), c.int("limit")).await };
                c.io.output(&c.until(runs).await?)
            })
            .text("status", "", "queued, in_progress, completed, failure, …")
            .int("limit", 20, "How many runs (at most 100)"),
            cmd("dispatch OWNER/REPO WORKFLOW", "Start a workflow that has a workflow_dispatch trigger", Args::Exactly(2), dispatch)
                .text("ref", "main", "Branch or tag")
                .list("input", "Workflow input NAME=VALUE (repeatable)"),
            change("cancel", "Cancel a queued or running workflow run", |_| Change::Cancel),
            change("rerun", "Run a finished workflow run again", |c| Change::Rerun { failed: c.on("failed") }).flag("failed", "Only the failed jobs"),
        ],
    )
}

enum Change {
    Cancel,
    Rerun { failed: bool },
}

async fn dispatch(c: &Call) -> Result<()> {
    let mut inputs = BTreeMap::new();
    for input in c.list("input") {
        let (name, value) = input.split_once('=').ok_or_else(|| invalid(anyhow!("inputs are NAME=VALUE")))?;
        inputs.insert(name.to_owned(), value.to_owned());
    }
    let branch = c.text("ref");
    let id = c.until(async { c.client("github.com").await?.dispatch_workflow(&c.args[0], &c.args[1], &branch, &inputs).await }).await?;
    let mut result = json!({"ref": branch, "repository": c.args[0], "result": "dispatched"});
    if id > 0 {
        result["run_id"] = id.into();
    }
    result["workflow"] = c.args[1].as_str().into();
    c.io.output(&result)
}
