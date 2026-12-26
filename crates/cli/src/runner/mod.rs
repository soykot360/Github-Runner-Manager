//! Runners on this computer.
mod add;
mod bulk;
mod names;
mod remove;

pub use add::default_workspace;

use crate::github::on_github;
use crate::shared::{blocking, can_wait, split_list};
use crate::tree::{Args, Call, Cmd, cmd, group};
use crate::{incomplete, invalid};
use anyhow::{Result, anyhow};
use ghrunner_core::runners::{self, Request, Step, find_remote, token_source};
use ghrunner_core::{platform, runnerpkg};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;
use zeroize::Zeroizing;

pub fn runner() -> Cmd {
    let control = |action: &'static str, short: &str| {
        let command = cmd(&format!("{action} NAME"), short, Args::Exactly(1), async move |c: &Call| {
            let name = c.args[0].clone();
            if c.on("dry-run") {
                return c.review(blocking(move || runners::plan_control(&name, action)).await);
            }
            let force = ["stop", "restart"].contains(&action) && c.on("force");
            runners::control_runner(&c.cancel, &name, action, force).await?;
            c.io.output(&json!({"action": action, "result": "done", "runner": name}))
        })
        .flag("dry-run", "Show what would change, and whether a job is running, without changing anything");
        if ["stop", "restart"].contains(&action) {
            can_wait(command.flag("force", "Act even if a job is running or its state is unknown; a running job is cancelled"))
        } else {
            command
        }
    };
    let package = |name: &str, short: &str, stage: bool| {
        cmd(&format!("{name} DIRECTORY"), short, Args::Exactly(1), async move |c: &Call| {
            if c.args[0].is_empty() {
                return Err(anyhow!("an existing destination directory is required"));
            }
            let (folder, os, arch) = (Path::new(&c.args[0]), platform::os(), platform::arch());
            let path = c.until(async { if stage { runnerpkg::stage(folder, os, arch).await } else { runnerpkg::download(folder, os, arch).await } }).await?;
            c.io.output(&json!({"path": path, "runner_version": runnerpkg::VERSION}))
        })
    };
    let packages = vec![
        package("download", "Download and verify the pinned runner archive for this platform", false),
        package("stage", "Prepare a private directory from the verified runner archive", true),
    ];
    let commands = vec![
        add::add(),
        add::clone(),
        add::adopt(),
        bulk::bulk(),
        names::rename(),
        names::scale(),
        names::register(),
        remove::remove(),
        control("start", "Start the runner service"),
        control("stop", "Stop the runner service"),
        control("restart", "Restart the runner service"),
        control("enable", "Start the runner when the computer starts"),
        control("disable", "Do not start the runner when the computer starts"),
        list(),
        cmd("logs NAME", "Show recent service and runner diagnostics with secrets removed", Args::Exactly(1), async |c: &Call| {
            c.io.print(&(runners::runner_logs(&c.cancel, &c.args[0], c.int("lines")).await? + "\n"))
        })
        .int("lines", 200, "Lines per log (at most 2000)"),
        can_wait(
            cmd("repair NAME", "Reinstall the service and reapply folder, Docker, login and outbound settings", Args::Exactly(1), async |c: &Call| {
                let name = c.args[0].clone();
                if c.on("dry-run") {
                    return c.review(blocking(move || runners::plan_repair(&name)).await);
                }
                c.io.output(&runners::repair_runner(&c.cancel, &name, c.on("force"), &c.steps()).await.map_err(incomplete)?)
            })
            .flag("force", "Repair even if a job is running or its state is unknown; a running job is cancelled")
            .flag("dry-run", "Show what would be reapplied without changing anything"),
        ),
        reconfigure(),
        change_user(),
        clean(),
        jit(),
        update(),
        can_wait(
            cmd("rollback NAME", "Switch back to the runner version the last update replaced", Args::Exactly(1), async |c: &Call| {
                if c.on("dry-run") {
                    return c.review(c.until(runners::plan_update(&c.args[0], "", true)).await);
                }
                c.io.output(&runners::rollback_runner_version(&c.cancel, &c.args[0], c.on("force"), &c.steps()).await?)
            })
            .flag("force", "Roll back even if a job is running or its state is unknown; a running job is cancelled")
            .flag("dry-run", "Show the switch without changing anything"),
        ),
        cmd("deps", "Install libraries the runner needs from the system's package sources", Args::None, async |c: &Call| {
            if c.on("dry-run") {
                let missing = blocking(|| runners::native_host().missing_dependencies(None)).await?;
                return c.io.output(&json!({"dry_run": true, "missing": missing}));
            }
            let text = runners::install_dependencies(&c.cancel).await?;
            c.io.output(&json!({"result": if text.is_empty() { "All runner libraries are present" } else { &text }}))
        })
        .flag("dry-run", "List the missing libraries without installing anything"),
        cmd("labels SCOPE TARGET RUNNER_ID [LABEL...]", "Replace a runner's custom labels on GitHub; built-in labels stay", Args::AtLeast(3), async |c: &Call| {
            on_github(c, &c.args[0], &c.args[1], async |client| client.set_labels(&c.args[0], &c.args[1], &c.args[2], &c.args[3..]).await).await
        }),
        cmd("delete-remote SCOPE TARGET RUNNER_ID", "Remove a runner from GitHub, e.g. when its computer is gone", Args::Exactly(3), async |c: &Call| {
            on_github(c, &c.args[0], &c.args[1], async |client| {
                client.delete_runner(&c.args[0], &c.args[1], &c.args[2]).await?;
                Ok(json!({"deleted": c.args[2]}))
            })
            .await
        }),
        cmd("jobs OWNER/REPO RUNNER_NAME", "Show recent jobs a runner ran in a repository", Args::Exactly(2), async |c: &Call| {
            on_github(c, "repo", &c.args[0], async |client| client.runner_jobs(&c.args[0], &c.args[1], c.int("runs")).await).await
        })
        .int("runs", 10, "How many recent workflow runs to scan (at most 50)"),
        cmd("inspect SCOPE TARGET RUNNER_ID", "Read a runner's status and labels from GitHub", Args::Exactly(3), async |c: &Call| {
            c.io.output(&c.within(30, async { c.github().await?.inspect_runner(&c.args[0], &c.args[1], &c.args[2]).await }).await?)
        }),
        group("package", "Work with official GitHub Actions runner packages", packages),
    ];
    group("runner", "Set up, operate and remove self-hosted runners", commands)
}

/// A runner name made of this computer's name.
pub fn default_name() -> String {
    let host = runners::hostname();
    let mut name = String::new();
    for letter in host.split('.').next().unwrap_or_default().chars() {
        if letter.is_ascii_alphanumeric() || "._-".contains(letter) {
            name.push(letter);
        } else if !name.ends_with('\0') {
            name.push('\0'); // one dash for each run of other characters
        }
    }
    let name = name.replace('\0', "-");
    let name = name.trim_matches(['-', '.', '_']);
    if name.is_empty() { "runner".into() } else { name.chars().take(40).collect() }
}

fn list() -> Cmd {
    cmd("list", "List runners set up on this computer with service and GitHub state", Args::None, async |c: &Call| {
        let mut found = blocking(|| Ok(runners::inventory())).await?;
        if c.on("github") {
            with_github(c, &mut found, 30).await;
        }
        c.io.output(&found)
    })
    .flag("github", "Also read online, offline and busy state from GitHub with an account")
}

/// Adds what GitHub says about each runner.
pub async fn with_github(c: &Call, found: &mut [runners::Status], seconds: u64) {
    for runner in found {
        let request = &runner.record.request;
        if request.target.host.is_empty() {
            continue; // the record can't be read, and the runner says so already
        }
        match c.within(seconds, async { find_remote(&c.client(&request.target.host).await?, &request.target, &request.name).await }).await {
            Ok(remote) => runner.github = Some(remote),
            Err(e) => runner.problem = format!("{} GitHub: {e:#}", runner.problem).trim().to_owned(),
        }
    }
}

/// Adds the flags for what a runner's jobs get.
fn job_settings(command: Cmd, replaces: &str) -> Cmd {
    command
        .list("env", format!("Variable for every job, as NAME=VALUE, such as HTTPS_PROXY=http://proxy:3128 (repeatable{replaces}). Kept in plain text: put secrets in GitHub's secrets"))
        .number("cpus", "Most processors the runner and its jobs may use together, such as 1.5 (Linux; 0: no limit)")
        .int("memory", 0, "Most memory they may use together, in MB (Linux; 0: no limit)")
}

/// Puts the job settings that were given into request.
fn apply_job_settings(c: &Call, request: &mut Request) -> Result<()> {
    if c.given("env") {
        let mut env = BTreeMap::new();
        for pair in c.list("env") {
            let added = pair.split_once('=').is_some_and(|(name, value)| env.insert(name.to_owned(), value.to_owned()).is_none());
            if !added {
                return Err(invalid(anyhow!("--env takes NAME=VALUE, once per name")));
            }
        }
        request.env = env;
    }
    if c.given("cpus") {
        let (cpus, percent) = (c.number("cpus"), (c.number("cpus") * 100.0).round());
        if !(0.0..f64::from(i32::MAX)).contains(&percent) || percent == 0.0 && cpus != 0.0 {
            return Err(invalid(anyhow!("--cpus takes a number of processors such as 1.5, or 0 for no limit")));
        }
        request.cpu_percent = percent as i64;
    }
    if c.given("memory") {
        request.memory_mb = c.int("memory");
    }
    Ok(())
}

fn reconfigure() -> Cmd {
    let command = cmd("reconfigure NAME", "Change folders, Docker, start at boot, outbound limit, labels, group, variables or limits in place", Args::Exactly(1), async |c: &Call| {
        let current = runners::as_installed(runners::load_record(&c.args[0]).map_err(invalid)?).request;
        let mut want = current.clone();
        if c.given("labels") {
            want.labels = split_list(&c.text("labels"));
        }
        if c.given("group") {
            want.group = c.text("group");
        }
        if c.given("outbound") {
            want.outbound = outbound(c);
        }
        if c.given("docker") {
            want.docker = c.on("docker");
            want.docker_rootful &= want.docker;
        }
        if c.given("start-at-boot") {
            want.start_at_boot = c.on("start-at-boot");
        }
        if c.on("no-folders") || c.given("read") || c.given("write") {
            want.folders = c.folders();
        }
        if c.on("no-env") {
            want.env.clear();
        }
        apply_job_settings(c, &mut want)?;
        want.validate().map_err(invalid)?;
        if c.on("dry-run") {
            return c.io.output(&json!({"current": current, "new": want}));
        }
        let (force, steps) = (c.on("force"), c.steps());
        let done = if want.labels != current.labels || want.group != current.group {
            runners::reconfigure_runner(&c.cancel, &c.client(&want.target.host).await?, &want, force, &steps).await
        } else {
            runners::reconfigure_host(&c.cancel, &want, force, &steps).await
        };
        c.io.output(&done.map_err(incomplete)?)
    })
    .long(
        "Only the flags given change. --read and --write replace the folder list;
--no-folders removes them all. --env replaces the variables; --no-env removes
them all. Access and Docker the runner no longer asks for
are undone as removal would undo them. Labels and group are changed on GitHub
with an account. Use change-user for another user; the workspace, profile and
registration settings need a new runner: use clone.",
    )
    .text("labels", "", "Extra labels, comma separated (replaces the current ones)")
    .text("group", "", "Runner group (organization runners only)")
    .text("outbound", "any", "any, or web (Linux)")
    .list("read", "Folder with read access (repeatable; replaces the list)")
    .list("write", "Folder with read and write access (repeatable; replaces the list)")
    .flag("no-folders", "Remove every extra folder")
    .flag("docker", "Docker access (--docker=false removes it)")
    .flag_on("start-at-boot", "Start the service when the computer starts")
    .flag("force", "Reconfigure even if a job is running; a running job is cancelled")
    .flag("no-env", "Remove every variable")
    .exclusive("env", "no-env")
    .flag("dry-run", "Show the current and new settings without changing anything");
    can_wait(job_settings(command, "; replaces the list"))
}

/// "any" is no limit.
fn outbound(c: &Call) -> String {
    let limit = c.text("outbound");
    limit.strip_prefix("any").unwrap_or(&limit).to_owned()
}

fn change_user() -> Cmd {
    let command = cmd("change-user NAME USER", "Run a runner as another operating-system user", Args::Exactly(2), async |c: &Call| {
        let (name, user, create) = (c.args[0].clone(), c.args[1].clone(), c.on("create"));
        let planned = (name.clone(), user.clone());
        let plan = blocking(move || runners::plan_change_user(&planned.0, &planned.1, create)).await.map_err(invalid)?;
        if c.on("dry-run") {
            return c.review(Ok(plan));
        }
        c.agreed(&format!("Move {name} to {user}?")).await?;
        c.io.output(&runners::change_user_host(&c.cancel, &name, &user, create, c.on("force"), &c.steps()).await.map_err(incomplete)?)
    })
    .long(
        "Moves a runner to USER, such as the user another runner already has. Runners
that share a user share its folder access, Docker access and login and outbound
policies, so their profile, outbound limit and rootful Docker must match.
The registration, labels and settings stay and GitHub needs no token. The work
folder is deleted and made again, empty, and a user that setup created and no
other runner uses is deleted with its home folder. A work folder that existed
before setup is never deleted, so such a runner cannot move.",
    )
    .example("ghrunner runner change-user web ghr-build --dry-run\nghrunner runner change-user web ghr-web --create --yes")
    .flag("create", "Create USER as a new dedicated user instead of using an existing one")
    .flag("force", "Move even if a job is running or its state is unknown; a running job is cancelled")
    .flag("dry-run", "Show what would change, without changing anything")
    .yes("Move without asking");
    can_wait(command)
}

fn clean() -> Cmd {
    let command = cmd("clean NAME", "Delete what jobs left in a runner's work folder to free disk space", Args::Exactly(1), async |c: &Call| {
        let name = c.args[0].clone();
        let planned = name.clone();
        let plan = blocking(move || runners::plan_clean(&planned)).await.map_err(invalid)?;
        if c.on("dry-run") {
            return c.review(Ok(plan));
        }
        c.agreed(&format!("Delete the job files of {name}?")).await?;
        let text = runners::clean_host(&c.cancel, &name, c.on("force"), &c.steps()).await?;
        c.io.output(&json!({"action": "clean", "result": text, "runner": name}))
    })
    .long(
        "Delete checkouts, downloaded actions and temporary files from the work folder.
The tool cache, the registration and all settings stay, and the next job
starts from a fresh checkout. The service stops meanwhile. A work folder that
existed before setup is never cleaned.",
    )
    .flag("force", "Clean even if a job is running or its state is unknown; a running job is cancelled")
    .flag("dry-run", "Show what would be deleted and kept, without changing anything")
    .yes("Clean without asking");
    can_wait(command)
}

fn jit() -> Cmd {
    cmd("jit NAME", "Run a JIT runner: a new single-use registration for each job", Args::Exactly(1), async |c: &Call| {
        let record = runners::load_record(&c.args[0]).map_err(invalid)?;
        let client = c.client(&record.request.target.host).await?;
        let token = token_source(move || async move { client.bearer_token().await });
        // The supervisor runs for long: its waiting notes show it is alive.
        let steps = |step: Step| c.io.say(&format!("[{}] {} {}", step.status, step.name, step.detail));
        c.io.output(&runners::supervise_jit(&c.cancel, &c.args[0], token, c.int("jobs"), c.on("force"), &steps).await.map_err(incomplete)?)
    })
    .long(
        "For each job, registers a single-use runner on GitHub with the account,
places its registration in the managed install, starts the sandboxed service
and waits until GitHub removes the runner after its one job. Runs until
--jobs jobs finished or it is interrupted; interrupting stops the service and
removes a runner that has not taken a job. Needs one administrator
authorization for the whole run. The account token stays in the helper's
memory; an App installation token lasts an hour, so App accounts run at most
that long. Run it under a process manager to keep it going.",
    )
    .int("jobs", 0, "Stop after this many jobs (0: until interrupted)")
    .flag("force", "Start even if a job is running or its state is unknown; a running job is cancelled")
}

fn update() -> Cmd {
    let command = cmd("update NAME", "Install another official runner version beside the current one and switch to it", Args::Exactly(1), async |c: &Call| {
        let mut version = c.text("version");
        if c.on("dry-run") {
            return c.review(c.until(runners::plan_update(&c.args[0], &version, false)).await);
        }
        if version == "latest" {
            version = c.until(runnerpkg::latest()).await?;
        }
        c.io.output(&runners::update_runner_version(&c.cancel, &c.args[0], &version, c.on("force"), &c.steps()).await?)
    })
    .long(
        r#"Download and verify an official actions/runner release, stop the service, switch
bin and externals to it and start again. The replaced version is kept for
rollback. --version takes an exact version, "latest", or nothing for the
version this app pins. Versions other than the pinned one are verified
against the SHA-256 published in their release notes."#,
    )
    .text("version", "", r#"Exact version such as 2.338.2, or "latest"; default: the pinned version"#)
    .flag("force", "Update even if a job is running or its state is unknown; a running job is cancelled")
    .flag("dry-run", "Show the versions, verification and effects without changing anything");
    can_wait(command)
}

/// Keeps a token out of memory once it is used.
type Secret = Zeroizing<String>;
