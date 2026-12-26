//! Looking after this computer: checks, health, roles, the audit trail and
//! the app's own updates.
use crate::invalid;
use crate::runner::{default_name, with_github};
use crate::shared::blocking;
use ghrunner_core::files::write_new;
use crate::tree::{Args, Call, Cmd, cmd, csv, group};
use anyhow::{Context, Result, anyhow, bail};
use ghrunner_core::appupdate::{self, Preferences};
use ghrunner_core::json;
use ghrunner_core::platform::{self, VERSION};
use ghrunner_core::runners::{self, AuditEntry, AuditReport, Health, Request, parse_target};
use serde_json::json;
use std::path::Path;
use std::time::Duration;

pub fn doctor() -> Cmd {
    let short = "Report this computer's OS, architecture and the tools runners use (git, Docker, service manager)";
    cmd("doctor", short, Args::None, async |c: &Call| {
        let has = |name| platform::look_path(name).is_ok();
        c.io.output(&json!({
            "arch": platform::arch(), "docker": has("docker"), "git": has("git"), "launchctl": has("launchctl"),
            "os": platform::os(), "sc.exe": has("sc.exe"), "systemctl": has("systemctl"),
        }))
    })
}

pub fn preflight() -> Cmd {
    cmd("preflight", "Check disk space, the workspace mount, GitHub connectivity and dependencies before setup", Args::None, async |c: &Call| {
        let url = if c.text("url").is_empty() { "https://github.com/octo/example".into() } else { c.text("url") };
        let request = Request { target: parse_target(&url).map_err(invalid)?, name: default_name(), workspace: c.text("workspace"), ..Request::default() };
        let checks = c.until(async { Ok(runners::preflight(&request).await) }).await?;
        c.io.output(&checks)?;
        checks.iter().find(|check| !check.ok).map_or(Ok(()), |check| Err(anyhow!("preflight found problems: {}", check.name)))
    })
    .text("url", "", "Repository or organization URL on github.com")
    .text("workspace", "", "Planned work folder")
}

pub fn monitor() -> Cmd {
    cmd("monitor", "Report memory, load, disk, runner services and alerts", Args::None, async |c: &Call| {
        loop {
            let mut found = blocking(|| Ok(runners::inventory())).await?;
            if c.on("github") {
                with_github(c, &mut found, 20).await;
            }
            let health = blocking(|| Ok(runners::host_health(found))).await?;
            match c.text("format").as_str() {
                "json" => c.io.output(&health)?,
                "csv" => c.io.print(&rows(&health))?,
                _ => return Err(invalid(anyhow!("--format is json or csv"))),
            }
            let pause = u64::try_from(c.int("watch")).unwrap_or(0);
            if pause == 0 {
                if c.on("fail-on-alert") && !health.alerts.is_empty() {
                    bail!("{} alerts", health.alerts.len());
                }
                return Ok(());
            }
            tokio::select! {
                () = c.cancel.cancelled() => return Ok(()),
                () = tokio::time::sleep(Duration::from_secs(pause)) => {}
            }
        }
    })
    .long(
        "Alerts: a stopped runner service, low disk (under 5 GiB or 10%), low memory
(under 5%), a runner GitHub reports offline (with --github), and runner
problems. --format csv writes one row per runner for spreadsheets.
--fail-on-alert exits 1 when there is an alert, for schedulers and probes.
--watch repeats every N seconds until interrupted.",
    )
    .flag("github", "Also read online, offline and busy state from GitHub with an account")
    .flag("fail-on-alert", "Exit 1 when there is an alert")
    .text("format", "json", "json or csv")
    .int("watch", 0, "Repeat every N seconds")
}

fn rows(health: &Health) -> String {
    let header = "time,runner,target,service_running,github_status,busy,problem\n".to_owned();
    let time = health.time.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
    let row = |s: &runners::Status| {
        let (status, busy) = s.github.as_ref().map_or_else(Default::default, |g| (g.status.clone(), g.busy.to_string()));
        let request = &s.record.request;
        csv(&[time.clone(), request.name.clone(), request.target.url(), s.service.running.to_string(), status, busy, s.problem.clone()]) + "\n"
    };
    header + &health.runners.iter().map(row).collect::<String>()
}

pub fn access() -> Cmd {
    let change = |usage: &str, short: &str, action: &'static str| {
        cmd(usage, short, Args::Exactly(1), async move |c: &Call| {
            let (kind, name) = match (c.text("user"), c.text("group")) {
                (user, group) if !user.is_empty() && group.is_empty() => ("user", user),
                (user, group) if user.is_empty() && !group.is_empty() => ("group", group),
                _ => return Err(invalid(anyhow!("pass exactly one of --user or --group"))),
            };
            c.io.output(&runners::access(&c.cancel, action, &c.args[0], kind, &name).await?)
        })
        .text("user", "", "OS account name")
        .text("group", "", "OS group name")
    };
    let commands = vec![
        cmd("list", "Show granted roles", Args::None, async |c: &Call| c.io.output(&runners::access(&c.cancel, "list", "", "", "").await?)),
        change("grant ROLE", "Give a role to a user or group", "grant"),
        change("revoke ROLE", "Take a role back", "revoke"),
    ];
    group("access", "Give OS users or groups a role for runners set up on this computer", commands).long(
        "Without a role, people manage only the runners they set up themselves.
  admin     every operation on every runner, roles and the audit trail
  operator  start, stop, restart, repair, update, roll back, logs, dependencies on every runner
  auditor   logs of every runner and the audit trail
  viewer    listing only (needs no role; recorded for your policy)
On Linux and macOS, granting a role to someone who is not an administrator
adds a sudo rule that lets them authorize only this program's helper, with
their own password; the helper then enforces the role. On Windows only
administrators can authorize the helper. Changes are recorded in the audit
trail. Administrators of this computer manage roles.",
    )
}

pub fn audit() -> Cmd {
    const UNREADABLE: &str = "unreadable audit reply";
    let commands = vec![
        cmd("list", "Show the newest audit entries", Args::None, async |c: &Call| {
            let text = runners::audit(&c.cancel, "list", c.int("limit")).await?;
            c.io.output(&json::decode::<Vec<AuditEntry>>(text.as_bytes()).context(UNREADABLE)?)
        })
        .int("limit", 200, "How many of the newest entries to show (at most 10000)"),
        cmd("verify", "Check every entry's hash and link; exits 1 if the trail was changed", Args::None, async |c: &Call| {
            let text = runners::audit(&c.cancel, "verify", 0).await?;
            let report: AuditReport = json::decode(text.as_bytes()).context(UNREADABLE)?;
            c.io.output(&report)?;
            if !report.ok {
                bail!("the audit trail failed verification: {}", report.problem);
            }
            Ok(())
        }),
        cmd("export FILE", "Write the kept audit entries as JSON Lines, exactly as recorded", Args::Exactly(1), async |c: &Call| {
            let text = runners::audit(&c.cancel, "export", 0).await?;
            write_new(&c.args[0], text.as_bytes()).map_err(invalid)?;
            c.io.output(&json!({"path": c.args[0]}))
        }),
    ];
    group("audit", "Read and check the trail of changes runner setup made on this computer", commands).long(
        "Every change the privileged helper makes (setup, repair, update, rollback,
start, stop, removal, dependency installs) is recorded with who asked, when
and the result. Entries form a hash chain; verify reports any edited, missing
or reordered entry. The trail is readable by administrators only, so each
command asks for administrator authorization. Keep the head hash that verify
prints somewhere else to also detect a rewritten trail.",
    )
}

pub fn update() -> Cmd {
    async fn channel(c: &Call) -> Result<String> {
        Ok(if c.text("channel").is_empty() { appupdate::preferences().await?.channel } else { c.text("channel") })
    }
    let preferences = cmd("preferences", "Show update preferences", Args::None, async |c: &Call| c.io.output(&appupdate::preferences().await?));
    let set = cmd("set CHANNEL HOURS", "Save a release channel and desktop check interval", Args::Exactly(2), async |c: &Call| {
        let hours = c.args[1].parse().map_err(|_| anyhow!("interval must be 0, 6 or 24 hours"))?;
        appupdate::set_preferences(Preferences { channel: c.args[0].clone(), hours }).await
    });
    let commands = vec![
        cmd("check", "Check for a newer authenticated application release", Args::None, async |c: &Call| {
            c.io.output(&c.until(appupdate::check(VERSION, &channel(c).await?, "cli")).await?)
        }),
        cmd("install", "Download, verify and install the newest release over this one", Args::None, async |c: &Call| {
            let mut update = c.until(appupdate::check(VERSION, &channel(c).await?, "cli")).await?;
            if update.status == "available" {
                update = appupdate::install(&c.cancel, update, "cli").await?; // it stops by itself while it still can
            }
            c.io.output(&update)
        }),
        cmd("download DIRECTORY", "Download and verify the compatible CLI package", Args::Exactly(1), async |c: &Call| {
            let update = c.until(appupdate::check(VERSION, &channel(c).await?, "cli")).await?;
            c.io.output(&c.until(appupdate::download(update, Path::new(&c.args[0]))).await?)
        }),
        cmd("verify FILE", "Verify a local file against its signed release", Args::Exactly(1), async |c: &Call| {
            c.io.output(&c.until(appupdate::verify_package(VERSION, &channel(c).await?, "cli", Path::new(&c.args[0]))).await?)
        }),
        Cmd { commands: vec![set], ..preferences },
    ];
    group("update", "Check, verify and install GitHub Runner Manager application updates", commands).shared("channel", "Override the configured stable or beta channel")
}
