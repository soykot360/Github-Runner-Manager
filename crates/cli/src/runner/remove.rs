//! Taking a runner off this computer.
use super::names::{Credentials, left_over, removal_page};
use crate::shared::blocking;
use crate::tree::{Args, Call, Cmd, cmd};
use crate::{incomplete, invalid};
use anyhow::{Result, anyhow};
use ghrunner_core::runners::{self, RemoveOptions, token_source};

pub fn remove() -> Cmd {
    cmd("remove NAME", "Uninstall the service and files; optionally unregister, delete the workspace or the user", Args::Exactly(1), run)
        .long(
            "Remove a runner from this computer. Each choice is separate:
  (default)           stop and uninstall the service, revoke folder and Docker access, delete runner files
  --unregister        also remove it from GitHub (removal token or account)
  --delete-workspace  also delete the work folder, if setup created it
  --delete-user       also delete the runner user, if setup created it
--force cancels a running job and goes on when a step fails, for example when
GitHub, the user or the runner's record is gone. What it could not undo is
listed as left behind.
To only stop or keep it from starting at boot, use stop or disable.
To remove a runner from GitHub when this computer is gone, use delete-remote.",
        )
        .flag("unregister", "Also remove the runner from GitHub")
        .flag("removal-token-stdin", "Read the removal token from standard input instead of using an account")
        .flag("delete-workspace", "Also delete the work folder if setup created it")
        .flag("delete-user", "Also delete the runner user if setup created it")
        .flag("force", "Remove even if a job is running (it is cancelled) or a step fails")
        .yes("Remove without asking")
        .flag("dry-run", "Show what would be removed or kept, without changing anything or requesting a token")
}

pub fn options(c: &Call) -> RemoveOptions {
    RemoveOptions { unregister: c.on("unregister"), delete_workspace: c.on("delete-workspace"), delete_user: c.on("delete-user"), force: c.on("force"), ..RemoveOptions::default() }
}

async fn run(c: &Call) -> Result<()> {
    let (name, mut options) = (c.args[0].clone(), options(c));
    let record = match runners::load_record(&name) {
        Ok(record) => Some(record),
        Err(e) if !options.force || runners::is_missing(&e) => return Err(invalid(e)),
        Err(_) => None, // a damaged record names no target to unregister from
    };
    options.unregister &= record.is_some();
    if c.on("dry-run") {
        return c.review(blocking(move || runners::plan_removal(&name, &options)).await);
    }
    if !c.on("yes") && !(c.io.terminal() && c.io.confirm(&c.cancel, &format!("Remove runner {name}?")).await) {
        return Err(invalid(anyhow!("pass --yes to remove without a terminal; nothing was changed")));
    }
    let (mut source, mut client) = (None, None);
    if let Some(target) = record.map(|r| r.request.target).filter(|_| options.unregister) {
        let from_stdin = c.on("removal-token-stdin");
        if from_stdin || !c.has_account().await {
            if !from_stdin {
                removal_page(c, &target);
            }
            source = Some(Credentials::removal(c.secret("Removal token", from_stdin).await?).source(&target, true));
        } else {
            match c.client(&target.host).await {
                Ok(found) => {
                    source = Some(runners::account_token(found.clone(), target, true));
                    client = Some(found);
                }
                Err(e) if !options.force => return Err(e),
                Err(e) => source = Some(token_source(move || async move { Err(e) })),
            }
        }
    }
    let mut record = runners::uninstall(&c.cancel, &name, options.clone(), source, &c.steps()).await.map_err(incomplete)?;
    left_over(c, client.as_ref(), &mut record, &options).await;
    c.io.output(&record)
}
