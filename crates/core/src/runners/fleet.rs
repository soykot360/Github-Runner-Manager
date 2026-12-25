//! A fleet file declares the runners this computer should have: "defaults" is
//! a template every entry starts from, each entry in "runners" overrides it.
//! "url" may stand in for "target". With "prune", managed runners the file
//! does not list are removed.
//!
//! ```json
//! {"defaults": {"url": "https://github.com/acme", "labels": ["build"], "docker": true},
//!  "runners": [{"name": "build-01"}, {"name": "build-02", "labels": ["build", "gpu"]}],
//!  "prune": false}
//! ```
use super::Progress;
use super::lifecycle::in_place;
use super::record::{Record, Removal, Step, load_record};
use super::request::{RESTRICTED, Request, default_user};
use super::service::{account_token, add, reconfigure_runner, uninstall};
use super::setup::RemoveOptions;
use super::target::{Target, parse_target};
use crate::githubapi::Client;
use crate::json;
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;
use tokio_util::sync::CancellationToken;

#[derive(Default, Deserialize)]
#[serde(default)]
struct FleetFile {
    defaults: Map<String, Value>,
    runners: Vec<Map<String, Value>>,
    prune: bool,
}

/// One step of a fleet plan.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FleetChange {
    pub runner: String,
    /// add, reconfigure, unchanged, remove or conflict.
    pub action: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<Request>,
}

/// Accepts JSON or YAML; both get the same strict decoding, which refuses
/// unknown fields.
fn read(data: &[u8]) -> Result<FleetFile> {
    let value = if data.trim_ascii_start().starts_with(b"{") {
        serde_json::from_slice(data)?
    } else {
        let mut value: yaml_serde::Value = yaml_serde::from_slice(data)?;
        value.apply_merge()?;
        serde_json::to_value(value)?
    };
    if value.is_null() {
        return Ok(FleetFile::default()); // an empty file
    }
    json::decode_strict(value)
}

/// Checks the fields of an entry on their own, so an error names the part of
/// the file it is in.
fn entry(mut fields: Map<String, Value>) -> Result<(Request, String)> {
    let url = match fields.remove("url") {
        None => String::new(),
        Some(Value::String(url)) => url,
        Some(_) => bail!("url must be text"),
    };
    Ok((json::decode_strict(fields.into())?, url))
}

fn overlay(base: &mut Map<String, Value>, over: Map<String, Value>) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(Value::Object(base)), Value::Object(over)) => overlay(base, over),
            (_, value) => _ = base.insert(key, value),
        }
    }
}

/// Reads a fleet file (JSON or YAML) into complete, validated requests, and
/// whether runners it does not list are removed.
pub fn parse_fleet(data: &[u8]) -> Result<(Vec<Request>, bool)> {
    let file = read(data).context("fleet file")?;
    if !(1..=200).contains(&file.runners.len()) {
        bail!("fleet file: list 1 to 200 runners");
    }
    entry(file.defaults.clone()).context("fleet defaults")?;
    let (mut requests, mut seen) = (vec![], HashSet::new());
    for (i, own) in file.runners.into_iter().enumerate() {
        let mut request = (|| -> Result<Request> {
            entry(own.clone())?;
            let mut fields = Map::from_iter([("start_at_boot".to_owned(), true.into())]);
            overlay(&mut fields, file.defaults.clone());
            overlay(&mut fields, own);
            let (mut request, url) = entry(fields)?;
            if !url.is_empty() {
                request.target = parse_target(&url)?;
            }
            // A target object (as fleet export writes it) can name a legacy host too.
            if request.target != Target::default() {
                request.target.supported()?;
            }
            Ok(request)
        })()
        .with_context(|| format!("fleet runner {}", i + 1))?;
        if request.user.is_empty() {
            (request.user, request.create_user) = (default_user(&request.name), true);
        }
        if request.jit {
            request.start_at_boot = false;
        }
        request.validate().with_context(|| format!("fleet runner {:?}", request.name))?;
        if !seen.insert(request.name.clone()) {
            bail!("fleet file lists {:?} twice", request.name);
        }
        requests.push(request);
    }
    Ok((requests, file.prune))
}

/// Drops differences that mean the same thing.
fn comparable(mut request: Request) -> Request {
    if request.profile == RESTRICTED {
        request.profile.clear();
    }
    request.adopt.clear(); // only matters the first time
    request.replace = false;
    request
}

/// What the file asks of a runner that exists, with those differences taken
/// from its record: carrying it out compares every setting.
fn aligned(want: &Request, have: &Request) -> Request {
    let mut request = Request { adopt: have.adopt.clone(), replace: have.replace, ..want.clone() };
    if want.is_restricted() && have.is_restricted() {
        request.profile = have.profile.clone();
    }
    request
}

/// Compares the file with the managed runners, changing nothing.
pub fn plan_fleet(want: &[Request], prune: bool, have: &[Record]) -> Vec<FleetChange> {
    let change = |runner: &str, action: &str, detail: String, request: Option<&Request>| FleetChange {
        runner: runner.into(),
        action: action.into(),
        detail,
        request: request.cloned(),
    };
    let mut plan: Vec<_> = want
        .iter()
        .map(|w| match have.iter().find(|r| r.request.name == w.name) {
            None => change(&w.name, "add", format!("set up on {}", w.target.url()), Some(w)),
            Some(r) if comparable(r.request.clone()) == comparable(w.clone()) => {
                if !r.installed || r.removal() != Removal::Never {
                    change(&w.name, "add", "finish its setup, which stopped partway".into(), Some(&Request { replace: w.replace, ..aligned(w, &r.request) }))
                } else if !r.steps.iter().all(Step::finished) {
                    change(&w.name, "reconfigure", "finish the last change, which stopped partway".into(), Some(&aligned(w, &r.request)))
                } else {
                    change(&w.name, "unchanged", String::new(), None)
                }
            }
            Some(Record { request: r, .. }) if in_place(&aligned(w, r), r).is_ok() => {
                change(&w.name, "reconfigure", "folders, Docker, start at boot, outbound, labels or group".into(), Some(&aligned(w, r)))
            }
            Some(_) => change(
                &w.name,
                "conflict",
                "the user, workspace, profile or registration settings differ; these need the runner set up again (remove it, or clone it under a new name)".into(),
                None,
            ),
        })
        .collect();
    if prune {
        let unlisted = have.iter().map(|r| &r.request.name).filter(|n| !want.iter().any(|w| w.name == **n));
        plan.extend(unlisted.map(|n| change(n, "remove", "not in the fleet file; unregisters it and removes what setup added".into(), None)));
    }
    plan
}

/// Carries out a plan. A plan with a conflict is refused before anything
/// changes. Each step runs on its own; a failure is reported in its detail and
/// the rest still run. account returns a client for a GitHub host. The plan
/// comes back with what happened, along with an error when a step failed.
pub async fn apply_fleet(
    cancel: &CancellationToken,
    mut plan: Vec<FleetChange>,
    account: impl AsyncFn(&str) -> Result<Client>,
    force: bool,
    progress: Progress<'_>,
) -> (Vec<FleetChange>, Result<()>) {
    if let Some(conflict) = plan.iter().find(|c| c.action == "conflict") {
        let refused = anyhow!("{}: {}; nothing was changed", conflict.runner, conflict.detail);
        return (vec![], Err(refused));
    }
    let mut failed = 0;
    for change in plan.iter_mut().filter(|c| c.action != "unchanged") {
        if cancel.is_cancelled() {
            change.detail = "not started: cancelled".into();
            failed += 1;
            continue;
        }
        change.detail = match apply_change(cancel, change, &account, force, progress).await {
            Ok(()) => "done".into(),
            Err(e) => {
                failed += 1;
                format!("failed: {e:#}")
            }
        };
        change.request = None;
    }
    let result = if failed == 0 { Ok(()) } else { Err(anyhow!("{failed} of {} fleet changes failed", plan.len())) };
    (plan, result)
}

async fn apply_change(cancel: &CancellationToken, change: &FleetChange, account: &impl AsyncFn(&str) -> Result<Client>, force: bool, progress: Progress<'_>) -> Result<()> {
    let target = match &change.request {
        Some(request) => request.target.clone(),
        None => load_record(&change.runner)?.request.target,
    };
    let client = account(super::request::first_set(&target.host, "github.com")).await?;
    match (change.action.as_str(), &change.request) {
        ("add", Some(request)) => add(cancel, request, account_token(client, target, false), progress).await?,
        ("reconfigure", Some(request)) => reconfigure_runner(cancel, &client, request, force, progress).await?,
        ("remove", _) => {
            let options = RemoveOptions { unregister: true, force, ..RemoveOptions::default() };
            uninstall(cancel, &change.runner, options, Some(account_token(client, target, true)), progress).await?
        }
        (other, _) => bail!("unknown fleet action {other}"),
    };
    Ok(())
}

/// The managed runners as a fleet file that plans as unchanged on this
/// computer.
pub fn export_fleet(have: &[Record]) -> Result<String> {
    #[derive(Serialize)]
    struct Export {
        runners: Vec<Request>,
    }
    let runners = have.iter().map(|r| Request { adopt: String::new(), ..r.request.clone() }).collect();
    Ok(serde_json::to_string_pretty(&Export { runners })?)
}
