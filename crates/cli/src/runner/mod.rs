//! Runners on this computer.
mod add;
mod bulk;
mod names;
mod remove;

pub use add::default_workspace;

use crate::github::on_github;
use crate::shared::{blocking, can_wait, read_token, split_list};
use crate::tree::{Args, Call, Cmd, cmd, group};
use crate::{incomplete, invalid};
use anyhow::{Context, Result, anyhow};
use ghrunner_core::runners::{self, AutoScale, Request, Step, find_remote, parse_target, token_source};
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
        autoscale(),
        clean_schedule(),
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
        cmd("usage NAME", "Show the processor, memory and disk a runner and its job use now", Args::Exactly(1), async |c: &Call| {
            c.io.output(&runners::runner_usage(&c.cancel, &c.args[0]).await?)
        }),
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
        edit_user(),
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
        cmd("jobs OWNER/REPO|ORG RUNNER_NAME", "Show recent jobs a runner ran in a repository, or in the most recently changed ones of an organization", Args::Exactly(2), async |c: &Call| {
            let (target, runner, runs) = (&c.args[0], &c.args[1], c.int("runs"));
            if target.contains('/') {
                on_github(c, "repo", target, async |client| client.runner_jobs(target, runner, runs).await).await
            } else {
                on_github(c, "org", target, async |client| client.organization_jobs(target, runner, runs).await).await
            }
        })
        .int("runs", 10, "How many recent workflow runs to scan (at most 100)"),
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
        .number("cpus", "Most processors the runner and its jobs may use together, such as 1.5 (Linux and Windows; 0: no limit)")
        .int("memory", 0, "Most memory they may use together, in MB (Linux and Windows; 0: no limit)")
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
    let command = cmd("reconfigure NAME", "Change any setting of a runner that is set up", Args::Exactly(1), async |c: &Call| {
        let current = runners::as_installed(runners::load_record(&c.args[0]).map_err(invalid)?).request;
        let mut want = current.clone();
        if c.given("labels") {
            want.labels = split_list(&c.text("labels"));
        }
        if c.given("group") {
            want.group = c.text("group");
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
        apply_policies(c, &mut want);
        if c.given("url") {
            want.target = parse_target(&c.text("url")).map_err(invalid)?;
            if want.target.scope == "repo" {
                want.group.clear(); // groups belong to organizations
            }
        }
        if c.given("workspace") {
            want.workspace = c.text("workspace");
        }
        match (c.text("create-user"), c.text("existing-user")) {
            (new, _) if !new.is_empty() => (want.user, want.create_user) = (new, true),
            (_, user) if !user.is_empty() && user != current.user => (want.user, want.create_user) = (user, false),
            _ => {}
        }
        if c.given("ephemeral") {
            want.ephemeral = c.on("ephemeral");
        }
        if c.given("disable-update") {
            want.disable_update = c.on("disable-update");
        }
        if c.given("jit") {
            want.jit = c.on("jit");
        }
        if want.jit {
            (want.ephemeral, want.start_at_boot) = (false, false);
        }
        want.validate().map_err(invalid)?;
        let planned = want.clone();
        let plan = blocking(move || runners::plan_sync(&planned)).await.map_err(invalid)?;
        if c.on("dry-run") {
            return c.io.output(&json!({"current": current, "new": want, "review": plan}));
        }
        let (force, steps) = (c.on("force"), c.steps());
        let all = blocking(move || runners::synced(&want)).await.map_err(invalid)?;
        let token = if c.on("registration-token-stdin") && all.iter().any(|one| runners::registers_again(&one.before, &one.want)) {
            read_token(c.io.line(&c.cancel).await?.as_bytes()).map_err(invalid)?.to_string()
        } else {
            String::new()
        };
        let client = if token.is_empty() && runners::needs_github(&all) { Some(c.client("github.com").await?) } else { None };
        let done = runners::sync(&c.cancel, client.as_ref(), &token, all, |wanted| runners::sync_host(&c.cancel, wanted, force, &steps)).await;
        c.io.output(&done.map_err(incomplete)?)
    })
    .long(
        "Only the flags given change, for the runner and its copies NAME-2, NAME-3 and
so on; a copy keeps its name and work folder. --read and --write replace the folder list;
--no-folders removes them all. --env replaces the variables; --no-env removes
them all. Access and Docker the runner no longer asks for
are undone as removal would undo them. Labels and group are changed on GitHub
with an account. --url, --ephemeral, --disable-update and --jit=false register
the runner again under its name: with an account, or with a token from the
settings page through --registration-token-stdin. A new work folder or user
starts empty, and the old one goes if setup made it. Runners that share a user
change their profile, outbound limit and rootful Docker together: use edit-user,
unless they are a runner and its copies.",
    )
    .example("ghrunner runner reconfigure build --profile standard --docker-rootful --dry-run\nghrunner runner reconfigure build --url https://github.com/OWNER/OTHER --ephemeral")
    .text("url", "", "Move it to this repository or organization on github.com")
    .flag("registration-token-stdin", "Read the registration token this change needs from standard input instead of using an account")
    .text("workspace", "", "Work folder outside any home folder (empty: the default)")
    .text("create-user", "", "Run jobs as this new non-admin user")
    .text("existing-user", "", "Run jobs as this existing non-admin user")
    .exclusive("create-user", "existing-user")
    .text("profile", runners::RESTRICTED, PROFILE)
    .flag("docker-rootful", ROOTFUL)
    .flag("ephemeral", "Take one job, then unregister (--ephemeral=false: stay)")
    .flag("disable-update", "Turn off the runner's automatic updates (--disable-update=false: on)")
    .flag("jit", "Register a single-use runner for each job (--jit=false: register it for good)")
    .text("labels", "", "Extra labels, comma separated (replaces the current ones)")
    .text("group", "", "Runner group (organization runners only)")
    .text("outbound", "any", OUTBOUND)
    .list("read", "Folder with read access (repeatable; replaces the list)")
    .list("write", "Folder with read and write access (repeatable; replaces the list)")
    .flag("no-folders", "Remove every extra folder")
    .flag("docker", "Docker access (--docker=false removes it); on Windows through the docker-users group, which is administrator-equivalent")
    .flag_on("start-at-boot", "Start the service when the computer starts")
    .flag("force", "Reconfigure even if a job is running; a running job is cancelled")
    .flag("no-env", "Remove every variable")
    .exclusive("env", "no-env")
    .flag("dry-run", "Show the current and new settings without changing anything");
    can_wait(job_settings(command, "; replaces the list"))
}

const PROFILE: &str = "restricted: no login, SSH or sudo, sandboxed service, rootless Docker only; standard: none of these limits";
const ROOTFUL: &str = "Use the computer's own Docker through the docker group, docker-users on Windows (administrator-equivalent; needs the standard profile); --docker-rootful=false: rootless";

/// Puts the given profile, Docker and outbound flags into request.
fn apply_policies(c: &Call, request: &mut Request) {
    if c.given("profile") {
        request.profile = c.text("profile");
    }
    if c.given("docker") {
        request.docker = c.on("docker");
        request.docker_rootful = request.docker && (request.docker_rootful || cfg!(windows)); // Windows has no rootless Docker
    }
    if c.given("docker-rootful") {
        request.docker_rootful = c.on("docker-rootful");
        request.docker |= request.docker_rootful;
    }
    if c.given("outbound") {
        request.outbound = outbound(c);
    }
}

fn edit_user() -> Cmd {
    cmd("edit-user USER", "Change what a user of runners may do, for all its runners at once", Args::Exactly(1), async |c: &Call| {
        let user = c.args[0].clone();
        let mut runners = blocking(runners::list_strict).await?;
        runners.retain(|r| r.request.user == user && !r.removed());
        let mut to = runners.pop().with_context(|| format!("no runner here runs as {user}")).map_err(invalid)?.request;
        apply_policies(c, &mut to);
        let planned = to.clone();
        let plan = blocking(move || runners::plan_edit_user(&planned)).await.map_err(invalid)?;
        if c.on("dry-run") {
            return c.review(Ok(plan));
        }
        c.agreed(&format!("Change {user} and restart its runners?")).await?;
        c.io.output(&runners::edit_user_host(&c.cancel, &to, c.on("force"), &c.steps()).await.map_err(incomplete)?)
    })
    .long(
        "Runners that share a user share its profile, Docker access and outbound limit,
so these change for all of them together. Only the flags given change.",
    )
    .example("ghrunner runner edit-user ghr-build --profile standard --docker-rootful --dry-run")
    .text("profile", runners::RESTRICTED, PROFILE)
    .flag("docker", "Docker access (--docker=false removes it)")
    .flag("docker-rootful", ROOTFUL)
    .text("outbound", "any", OUTBOUND)
    .flag("force", "Go ahead even if a job is running or its state is unknown; running jobs are cancelled")
    .flag("dry-run", "Show what would change, without changing anything")
    .yes("Change without asking")
}

const OUTBOUND: &str = "any, web (only DNS, HTTP and HTTPS ports, to any host; Linux, Windows), or sites:NAME,NAME (only GitHub and these websites, such as registry.npmjs.org or *.example.com; Linux)";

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
before setup is never deleted, so such a runner cannot move. The copies of a
runner move with it.",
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

fn clean_schedule() -> Cmd {
    cmd("clean-schedule NAME DAYS", "Clean a runner's work folder by itself every so many days (0: no longer)", Args::Exactly(2), async |c: &Call| {
        let days = c.args[1].parse().map_err(|_| invalid(anyhow!("DAYS must be a whole number")))?;
        c.io.output(&runners::schedule_clean_host(&c.cancel, &c.args[0], days).await?)
    })
    .long(
        "Deletes what jobs left in the work folder every DAYS days, like runner clean,
also when nobody is signed in. While a job runs it waits and looks again an
hour later. The computer starts a protected copy of this program every hour
for it; 0 days turns it off. The audit trail shows each cleaning. The copies
of a runner get the same schedule.",
    )
    .example("ghrunner runner clean-schedule web 7\nghrunner runner clean-schedule web 0")
}

fn autoscale() -> Cmd {
    cmd("autoscale NAME", "Add and remove copies of a runner with the jobs that wait for it", Args::Exactly(1), async |c: &Call| {
        let record = runners::load_record(&c.args[0]).map_err(invalid)?;
        let number = |flag: &str| usize::try_from(c.int(flag)).map_err(|_| invalid(anyhow!("--{flag} must not be negative")));
        let idle = u32::try_from(c.int("idle")).map_err(|_| invalid(anyhow!("--idle is out of range")))?;
        let want = AutoScale { min: number("min")?, max: number("max")?, idle_minutes: idle };
        let client = c.client(&record.request.target.host).await?;
        let token = token_source(move || async move { client.bearer_token().await });
        let steps = |step: Step| c.io.say(&format!("[{}] {} {}", step.status, step.name, step.detail));
        c.io.output(&runners::autoscale_host(&c.cancel, &c.args[0], token, want, &steps).await.map_err(incomplete)?)
    })
    .long(
        "Looks for waiting jobs whose labels this runner has, in its repository or in
the 10 most recently changed repositories of its organization. It adds copies
(NAME-2, NAME-3 and so on) up to --max, and removes copies that run no job
after fewer were enough for --idle minutes, down to --min. Runs until
interrupted; the copies then stay as they are. Needs one administrator
authorization for the whole run. The account token stays in the helper's
memory; an App installation token lasts an hour, so App accounts run at most
that long. Run it under a process manager to keep it going.",
    )
    .example("ghrunner runner autoscale web --min 1 --max 4")
    .int("min", 1, "Runners that always stay, counting NAME itself")
    .int("max", 4, "The most runners, counting NAME itself")
    .int("idle", 10, "Minutes that fewer must be enough before a copy goes")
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
