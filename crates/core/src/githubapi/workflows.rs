use super::{AccessError, Client, StatusCode, valid_repository};
use crate::json;
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::LazyLock;
use url::form_urlencoded::byte_serialize;

/// One run of a workflow.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkflowRun {
    pub id: i64,
    pub name: String,
    /// The run-name, when the workflow sets one.
    #[serde(rename = "display_title")]
    pub title: String,
    pub status: String,
    pub conclusion: String,
    #[serde(rename = "head_branch")]
    pub branch: String,
    #[serde(rename = "head_sha")]
    pub sha: String,
    pub event: String,
    #[serde(rename = "html_url")]
    pub url: String,
    #[serde(rename = "created_at")]
    pub created: String,
    #[serde(rename = "run_attempt")]
    pub attempt: i64,
}

fn repo_path(repository: &str) -> Result<String> {
    if !valid_repository(repository) {
        bail!("repository must be OWNER/NAME");
    }
    Ok(format!("/repos/{repository}"))
}

fn run_path(repository: &str, run: i64) -> Result<String> {
    let base = repo_path(repository).map_err(|e| anyhow!("{e}\ninvalid run"))?;
    if run < 1 {
        bail!("invalid run");
    }
    Ok(format!("{base}/actions/runs/{run}"))
}

impl Client {
    /// Recent runs; status filters (queued, in_progress, completed, …).
    pub async fn workflow_runs(&self, repository: &str, status: &str, count: i64) -> Result<Vec<WorkflowRun>> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Runs {
            workflow_runs: Vec<WorkflowRun>,
        }
        let base = repo_path(repository)?;
        let count = if (1..=100).contains(&count) { count } else { 20 };
        let mut path = format!("{base}/actions/runs?per_page={count}");
        if !status.is_empty() {
            path += "&status=";
            path.extend(byte_serialize(status.as_bytes()));
        }
        Ok(self.get::<Runs>(&path).await?.workflow_runs)
    }

    /// Starts a workflow that has a workflow_dispatch trigger and returns the
    /// new run's ID. GitHub reports it from API version 2026-03-10 on; a 204
    /// without one leaves the ID 0.
    pub async fn dispatch_workflow(&self, repository: &str, workflow: &str, git_ref: &str, inputs: &BTreeMap<String, String>) -> Result<i64> {
        static FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([0-9]+|[A-Za-z0-9._-]+\.ya?ml)$").unwrap());
        static REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._/-]{1,255}$").unwrap());
        static INPUT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_-]{0,99}$").unwrap());
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Started {
            workflow_run_id: i64,
        }
        let base = repo_path(repository)?;
        if !FILE.is_match(workflow) || !REF.is_match(git_ref) || git_ref.contains("..") {
            bail!("name the workflow by file name (build.yml) or ID, and a branch or tag");
        }
        if let Some(name) = inputs.keys().find(|k| !INPUT.is_match(k)) {
            bail!("invalid workflow input name {name:?}");
        }
        let mut body = json!({"ref": git_ref});
        if !inputs.is_empty() {
            body["inputs"] = json!(inputs);
        }
        let path = format!("{base}/actions/workflows/{workflow}/dispatches");
        match self.exchange(Method::POST, &path, StatusCode::OK, Some(body)).await.1 {
            Err(e) if e.downcast_ref::<AccessError>().is_some_and(|a| a.http == 204) => Ok(0),
            result => {
                let started: Started = json::decode(&result?).map_err(|_| anyhow!("invalid GitHub response"))?;
                Ok(started.workflow_run_id)
            }
        }
    }

    /// Cancels a queued or running workflow run.
    pub async fn cancel_run(&self, repository: &str, run: i64) -> Result<()> {
        self.call(Method::POST, &format!("{}/cancel", run_path(repository, run)?), StatusCode::ACCEPTED).await
    }

    /// Runs a finished workflow run again, or only its failed jobs.
    pub async fn rerun_run(&self, repository: &str, run: i64, failed_only: bool) -> Result<()> {
        let action = if failed_only { "rerun-failed-jobs" } else { "rerun" };
        self.call(Method::POST, &format!("{}/{action}", run_path(repository, run)?), StatusCode::CREATED).await
    }
}
