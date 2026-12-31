//! One change to several runners.
use super::names::left_over;
use super::remove::options;
use crate::invalid;
use crate::shared::can_wait;
use crate::tree::{Args, Call, Cmd, cmd};
use anyhow::{Context, Result, anyhow};
use ghrunner_core::githubapi::Client;
use ghrunner_core::runners::{self, HelperRequest, account_token};
use serde_json::json;
use std::collections::HashMap;

pub fn bulk() -> Cmd {
    let command = cmd(
        "bulk ACTION [NAME...]",
        "Start, stop, restart, enable, disable, repair, update, clean or remove several runners under one authorization",
        Args::AtLeast(1),
        run,
    )
    .long(
        "ACTION is start, stop, restart, enable, disable, repair, update, clean or remove. Name
the runners, or pass --all for every runner you may manage. Each change is
checked and recorded on its own; one failure does not stop the others. remove
takes --unregister, --delete-workspace and --delete-user as runner remove
does. clean and remove ask first unless you pass --yes.",
    )
    .flag("all", "Every runner you may manage")
    .flag("force", "Act even if a job is running; running jobs are cancelled. remove also goes on when a step fails")
    .flag("unregister", "remove: also remove them from GitHub, with an account")
    .flag("delete-workspace", "remove: also delete the work folders setup created")
    .flag("delete-user", "remove: also delete the users setup created")
    .yes("clean, remove: without asking")
    .flag("dry-run", "List the operations without changing anything")
    .text("version", "", "update: the runner version (default: the pinned one)");
    can_wait(command)
}

async fn run(c: &Call) -> Result<()> {
    let (action, mut names) = (&c.args[0], c.args[1..].to_vec());
    if c.on("all") != names.is_empty() {
        return Err(invalid(anyhow!("name the runners, or pass --all")));
    }
    if c.on("all") {
        names = runners::list().into_iter().map(|r| r.request.name).collect();
    }
    let options = options(c);
    let mut requests = runners::bulk_requests(action, &names, options.force, &c.text("version"), &options).map_err(invalid)?;
    if c.on("dry-run") || requests.is_empty() {
        return c.io.output(&requests);
    }
    let mut clients = HashMap::new();
    match action.as_str() {
        "clean" => c.agreed(&format!("Delete the job files of {}?", names.join(", "))).await?,
        "remove" => {
            c.agreed(&format!("Remove {}?", names.join(", "))).await?;
            clients = add_removal_tokens(c, &mut requests).await?;
        }
        _ => {}
    }
    let (results, outcome) = runners::batch(&c.cancel, requests, &c.steps()).await;
    let mut report = vec![];
    for (name, result) in names.iter().zip(results) {
        let mut row = json!({"action": action});
        if let Some(mut record) = result.record.filter(|_| action == "remove" && result.error.is_empty()) {
            left_over(c, clients.get(name), &mut record, &options).await;
            if !record.left.is_empty() {
                row["left"] = record.left.join("; ").into();
            }
        }
        row["result"] = [result.error, result.text].into_iter().find(|t| !t.is_empty()).unwrap_or_else(|| "done".into()).into();
        row["runner"] = name.as_str().into();
        report.push(row);
    }
    c.io.output(&report)?;
    outcome
}

/// Puts a removal token into every request that unregisters a runner, and
/// returns the account used for each. Runners of one target share a token.
async fn add_removal_tokens(c: &Call, requests: &mut [HelperRequest]) -> Result<HashMap<String, Client>> {
    let (mut tokens, mut clients) = (vec![], HashMap::new());
    for request in requests {
        let Some(options) = request.remove.as_mut().filter(|o| o.unregister) else { continue };
        let Some(record) = runners::load_record(&request.name).ok().filter(|r| r.registered) else {
            continue; // reported by the removal itself
        };
        let target = record.request.target;
        let ready = async {
            let client = c.client(&target.host).await?;
            let known = tokens.iter().find(|(t, _)| *t == target).map(|(_, token): &(_, String)| token.clone());
            clients.insert(request.name.clone(), client.clone());
            match known {
                Some(token) => Ok(token),
                None => c.until(account_token(client, target.clone(), true)()).await,
            }
        };
        match ready.await {
            Ok(token) => {
                options.token = token.clone();
                tokens.push((target, token));
            }
            Err(_) if options.force => {}
            Err(e) => return Err(anyhow!("{e:#}; nothing was changed")).context(request.name.clone()),
        }
    }
    Ok(clients)
}
