//! This computer's runners declared in a file.
use crate::invalid;
use ghrunner_core::files::read_limited;
use crate::tree::{Args, Call, Cmd, cmd, group};
use anyhow::{Result, bail};
use ghrunner_core::runners::{self, FleetChange};

pub fn fleet() -> Cmd {
    let commands = vec![
        cmd("plan FILE", "Show what apply would change, changing nothing", Args::Exactly(1), async |c: &Call| c.io.output(&plan(&c.args[0])?)),
        cmd("apply FILE", "Make this computer's runners match the file", Args::Exactly(1), apply)
            .flag("force", "Go ahead while a job may be running; it is cancelled")
            .yes("Apply without asking"),
        cmd("export", "Print this computer's managed runners as a fleet file", Args::None, async |c: &Call| {
            c.io.print(&(runners::export_fleet(&installed()?)? + "\n"))
        }),
    ];
    group("fleet", "Declare this computer's runners in a file; plan and apply the difference", commands).long(
        r#"A fleet file is JSON or YAML: "defaults" is a template every runner starts from,
each entry in "runners" overrides it, "url" may stand in for "target", and
"prune": true removes managed runners the file does not list.

  {"defaults": {"url": "https://github.com/acme", "labels": ["build"], "docker": true},
   "runners": [{"name": "build-01"}, {"name": "build-02", "labels": ["build", "gpu"]}]}

plan shows what apply would add, reconfigure in place, remove or leave alone.
Changes that need a runner set up again are conflicts: apply refuses the whole
plan until they are resolved. apply uses an account for registration tokens,
labels, groups and unregistering."#,
    )
}

/// This computer's runners as they are now.
fn installed() -> Result<Vec<runners::Record>> {
    Ok(runners::list_strict()?.into_iter().map(runners::as_installed).collect())
}

fn plan(file: &str) -> Result<Vec<FleetChange>> {
    let (want, prune) = runners::parse_fleet(&read_limited(file, 1 << 20)?).map_err(invalid)?;
    Ok(runners::plan_fleet(&want, prune, &installed()?))
}

async fn apply(c: &Call) -> Result<()> {
    let plan = plan(&c.args[0])?;
    c.io.output(&plan)?;
    let pending = plan.iter().filter(|change| change.action != "unchanged").count();
    if pending == 0 {
        return Ok(());
    }
    if !c.on("yes") && !c.io.confirm(&c.cancel, &format!("Apply {pending} changes?")).await {
        bail!("cancelled; nothing was changed");
    }
    let (done, result) = runners::apply_fleet(&c.cancel, plan, async |host| c.client(host).await, c.on("force"), &c.steps()).await;
    c.io.output(&done)?;
    result
}
