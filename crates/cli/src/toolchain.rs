//! Tools for jobs, from their publishers.
use crate::invalid;
use crate::tree::{Args, Call, Cmd, cmd, group};
use anyhow::{Result, anyhow};
use ghrunner_core::runners::{self, ToolRequest, tool_platform};
use ghrunner_core::toolchain::{Tool, valid_spec};
use serde_json::json;

pub fn toolchain() -> Cmd {
    let change = |usage: &str, short: &str, action: &'static str| {
        let args = Args::Exactly(usage.split(' ').count() - 1);
        cmd(usage, short, args, async move |c: &Call| {
            let request = request(c, action).map_err(invalid)?;
            if c.on("dry-run") {
                return dry_run(c, &request).await;
            }
            let (state, result) = runners::change_toolchain(&c.cancel, request, &c.steps()).await;
            result?;
            c.io.output(&state)
        })
        .list("runner", "Managed runner to change (repeatable)")
        .flag("all", "Every managed runner (administrators)")
        .flag("dry-run", "Show what would be downloaded and changed, without changing anything")
    };
    let commands = vec![
        cmd("versions TOOL", "List the versions the publisher offers for this computer", Args::Exactly(1), async |c: &Call| {
            let tool = Tool::lookup(&c.args[0]).map_err(invalid)?;
            c.io.output(&c.until(tool.versions(&tool_platform())).await?)
        }),
        cmd("list", "Show stored versions, what each runner has, pins and history", Args::None, async |c: &Call| c.io.output(&runners::load_tool_state()?)),
        change("install TOOL VERSION", "Download, verify and add a version to runners", "install")
            .flag("copy", "Give each runner a writable copy instead of a link to the shared read-only copy"),
        change("update TOOL", "Install the newest version the pin allows beside the current one", "update").text("version", "", "Use this version or prefix instead of the pin"),
        change("pin TOOL VERSION", "Limit update to a version or prefix (\"\" removes the pin)", "pin"),
        change("remove TOOL VERSION", "Remove a version from runners", "remove").flag("purge", "Also delete the shared copy when no runner links to it"),
        change("rollback TOOL", "Remove the version the last update added", "rollback"),
        change("repair TOOL VERSION", "Download and verify a version again and re-add it where it is used", "repair"),
    ];
    group("toolchain", "Install verified Node.js, Python, Go, Java and .NET builds for runners", commands).long(
        "Toolchains come from their publishers (nodejs.org, actions/python-versions,
go.dev, Eclipse Temurin, Microsoft) and are checked against the SHA-256 or
SHA-512 each publisher gives. One read-only copy is kept in a shared store;
each runner gets a link to it in its own tool cache, or a writable copy with
--copy, so actions/setup-node, setup-python, setup-go, setup-java find the
version without downloading. Changes to a runner's tool cache are made as the
runner user, and each install is proven by running the tool as that user.
Several versions live side by side; update installs the newest version the
pin allows beside the current one and rollback removes it again.
VERSION is exact (22.11.0), a prefix (22, 22.11), latest, or lts (Node, Java).",
    )
}

fn request(c: &Call, action: &str) -> Result<ToolRequest> {
    let runners = c.list("runner");
    if c.on("all") != runners.is_empty() {
        return Err(anyhow!("choose runners with --runner, or --all"));
    }
    let tool = Tool::lookup(&c.args[0])?.name().to_owned();
    let spec = if action == "update" { c.text("version") } else { c.args.get(1).cloned().unwrap_or_default() };
    valid_spec(&spec)?;
    Ok(ToolRequest { action: action.into(), tool, spec, runners, copy: action == "install" && c.on("copy"), purge: action == "remove" && c.on("purge") })
}

async fn dry_run(c: &Call, request: &ToolRequest) -> Result<()> {
    let mut artifact = json!("no download");
    if ["install", "update", "repair"].contains(&request.action.as_str()) {
        let spec = if request.spec.is_empty() && request.action == "update" { "latest" } else { &request.spec };
        artifact = serde_json::to_value(c.until(Tool::lookup(&request.tool)?.resolve(spec, &tool_platform())).await?)?;
    }
    c.io.output(&json!({"artifact": artifact, "request": request}))
}
