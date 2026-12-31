use super::runners::runner_id;
use super::{Client, Runner, RunnerLabel, StatusCode, runner_endpoint, valid_name, valid_repository};
use anyhow::{Result, anyhow, bail};
use futures_util::{StreamExt, TryStreamExt, stream};
use regex::Regex;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;
use std::sync::LazyLock;
use url::Url;

/// Requests that run side by side, few enough for GitHub's secondary limits.
const AT_ONCE: usize = 8;

/// What a saved account needs to manage runners at a scope, from GitHub's REST
/// documentation for the runner endpoints.
pub fn required_permission(scope: &str) -> &'static str {
    match scope {
        "repo" => "Classic token: repo. Fine-grained token or GitHub App: repository Administration (write)",
        "org" => "Classic token: admin:org. Fine-grained token or GitHub App: organization Self-hosted runners (write)",
        _ => "",
    }
}

fn check_labels(labels: &[String]) -> Result<()> {
    static LABEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$").unwrap());
    if !labels.iter().all(|l| LABEL.is_match(l)) {
        bail!("labels use letters, digits, dot, dash or underscore, up to 100 characters");
    }
    Ok(())
}

fn runner_path(scope: &str, target: &str, id: &str) -> Result<String> {
    let base = runner_endpoint(scope, target)?;
    runner_id(id)?;
    Ok(format!("{base}/{id}"))
}

fn group_path(scope: &str, target: &str, group: i64) -> Result<String> {
    if group < 1 || !valid_name(target) {
        bail!("invalid runner group");
    }
    if scope != "org" {
        bail!("runner groups require an organization");
    }
    Ok(format!("/orgs/{target}/actions/runner-groups/{group}"))
}

/// A workflow job as shown in runner activity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Job {
    pub id: i64,
    pub name: String,
    pub status: String,
    pub conclusion: String,
    #[serde(rename = "workflow_name")]
    pub workflow: String,
    #[serde(rename = "head_branch")]
    pub branch: String,
    pub runner_name: String,
    pub started_at: String,
    pub completed_at: String,
    #[serde(rename = "html_url")]
    pub url: String,
}

/// A single-use runner registration. encoded is a secret: it holds the runner's
/// credentials.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct JitConfig {
    pub runner: Runner,
    #[serde(rename = "encoded_jit_config")]
    pub encoded: String,
}

impl fmt::Debug for JitConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JitConfig").field("runner", &self.runner).finish_non_exhaustive()
    }
}

impl Client {
    /// Replaces a runner's custom labels. GitHub keeps the built-in read-only
    /// labels (self-hosted, OS, architecture) on its own.
    pub async fn set_labels(&self, scope: &str, target: &str, id: &str, labels: &[String]) -> Result<Vec<RunnerLabel>> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Saved {
            labels: Vec<RunnerLabel>,
        }
        let path = runner_path(scope, target, id)?;
        check_labels(labels)?;
        let saved: Saved = self.send(Method::PUT, &format!("{path}/labels"), StatusCode::OK, Some(json!({"labels": labels}))).await?;
        Ok(saved.labels)
    }

    /// Removes a runner from GitHub. It works when the host is gone.
    pub async fn delete_runner(&self, scope: &str, target: &str, id: &str) -> Result<()> {
        self.call(Method::DELETE, &runner_path(scope, target, id)?, StatusCode::NO_CONTENT).await
    }

    /// Adds a runner to a group or removes it; a runner that leaves a
    /// non-default group returns to the default group.
    pub async fn set_group_membership(&self, scope: &str, target: &str, group: i64, runner: i64, member: bool) -> Result<()> {
        const INVALID: &str = "invalid runner group or runner ID";
        let path = group_path(scope, target, group).map_err(|e| anyhow!("{e}\n{INVALID}"))?;
        if runner < 1 {
            bail!(INVALID);
        }
        let method = if member { Method::PUT } else { Method::DELETE };
        self.call(method, &format!("{path}/runners/{runner}"), StatusCode::NO_CONTENT).await
    }

    /// Grants or revokes one repository's use of an organization runner group
    /// whose visibility is "selected".
    pub async fn set_group_repository(&self, org: &str, group: i64, repository: &str, allowed: bool) -> Result<()> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Repository {
            id: i64,
        }
        let path = group_path("org", org, group)?;
        if !valid_repository(repository) {
            bail!("repository must be OWNER/NAME");
        }
        let repo: Repository = self.get(&format!("/repos/{repository}")).await?;
        if repo.id < 1 {
            bail!("GitHub returned an invalid repository");
        }
        let method = if allowed { Method::PUT } else { Method::DELETE };
        self.call(method, &format!("{path}/repositories/{}", repo.id), StatusCode::NO_CONTENT).await
    }

    /// The recent jobs a named runner ran in one repository. GitHub has no
    /// per-runner job endpoint, so this scans the latest runs.
    pub async fn runner_jobs(&self, repository: &str, runner: &str, runs: i64) -> Result<Vec<Job>> {
        if !valid_repository(repository) || runner.is_empty() {
            bail!("job activity needs OWNER/NAME and a runner name");
        }
        let runs = self.latest_runs(repository, if (1..=100).contains(&runs) { runs } else { 10 }, "").await?;
        self.jobs_of(runs, runner).await
    }

    /// The same for a runner of an organization: the runs are those of its
    /// most recently changed repositories, one page of them.
    pub async fn organization_jobs(&self, organization: &str, runner: &str, runs: i64) -> Result<Vec<Job>> {
        if !valid_name(organization) || runner.is_empty() {
            bail!("job activity needs an organization and a runner name");
        }
        let each = (if (1..=100).contains(&runs) { runs } else { 10 } / 2).max(1);
        let names = self.recent_repositories(organization).await?;
        let found: Vec<_> = stream::iter(names.into_iter().map(async |name| self.latest_runs(&name, each, "").await)).buffered(AT_ONCE).collect().await;
        // Actions can be off in some; only when none can be read is that the answer.
        let (read, mut failed): (Vec<_>, Vec<_>) = found.into_iter().partition(Result::is_ok);
        if read.is_empty() && let Some(Err(e)) = failed.pop() {
            return Err(e);
        }
        let mut jobs = self.jobs_of(read.into_iter().flatten().flatten().collect(), runner).await?;
        jobs.sort_by(|a, b| b.started_at.cmp(&a.started_at));
        Ok(jobs)
    }

    /// The labels each waiting job asks for: of a repository, or of the organization's most recently changed ones.
    pub async fn waiting_jobs(&self, scope: &str, target: &str) -> Result<Vec<Vec<String>>> {
        let repositories = if scope == "org" {
            self.recent_repositories(target).await?
        } else if valid_repository(target) {
            vec![target.to_owned()]
        } else {
            bail!("waiting jobs are read for a repository or an organization");
        };
        let of = repositories.iter().flat_map(|name| ["queued", "in_progress"].map(|status| (name, status)));
        let found: Vec<_> = stream::iter(of.map(async |(name, status)| self.latest_runs(name, 50, status).await)).buffered(AT_ONCE).collect().await;
        let (read, mut failed): (Vec<_>, Vec<_>) = found.into_iter().partition(Result::is_ok);
        if read.is_empty() && let Some(Err(e)) = failed.pop() {
            return Err(e);
        }
        let jobs = self.job_pages(read.into_iter().flatten().flatten().collect()).await?;
        let labels = |job: Value| job["labels"].as_array().map(|all| all.iter().filter_map(|label| Some(label.as_str()?.to_owned())).collect());
        Ok(jobs.into_iter().filter(|job| job["status"] == "queued").filter_map(labels).collect())
    }

    async fn recent_repositories(&self, organization: &str) -> Result<Vec<String>> {
        const REPOSITORIES: i64 = 10;
        if !valid_name(organization) {
            bail!("the name of the organization is not valid");
        }
        let found: Vec<Value> = self.get(&format!("/orgs/{organization}/repos?sort=pushed&per_page={REPOSITORIES}")).await?;
        Ok(found.into_iter().filter_map(|r| Some(r["full_name"].as_str()?.to_owned())).filter(|name| valid_repository(name)).collect())
    }

    /// An empty status means every one.
    async fn latest_runs(&self, repository: &str, count: i64, status: &str) -> Result<Vec<(String, i64)>> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Run {
            id: i64,
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Runs {
            workflow_runs: Vec<Run>,
        }
        let list: Runs = self.get(&format!("/repos/{repository}/actions/runs?per_page={count}{}", if status.is_empty() { String::new() } else { format!("&status={status}") })).await?;
        Ok(list.workflow_runs.into_iter().map(|run| (repository.to_owned(), run.id)).collect())
    }

    async fn job_pages(&self, runs: Vec<(String, i64)>) -> Result<Vec<Value>> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Jobs {
            jobs: Vec<Value>,
        }
        let pages = runs.into_iter().map(async |(repository, id)| self.get::<Jobs>(&format!("/repos/{repository}/actions/runs/{id}/jobs?per_page=100")).await);
        let pages: Vec<Jobs> = stream::iter(pages).buffered(AT_ONCE).try_collect().await?;
        Ok(pages.into_iter().flat_map(|page| page.jobs).collect())
    }

    async fn jobs_of(&self, runs: Vec<(String, i64)>, runner: &str) -> Result<Vec<Job>> {
        let jobs = self.job_pages(runs).await?.into_iter().filter_map(|j| serde_json::from_value::<Job>(j).ok());
        Ok(jobs.filter(|job| job.runner_name == runner).map(|job| if Url::parse(&job.url).is_ok_and(|u| u.scheme() == "https") { job } else { Job { url: String::new(), ..job } }).collect())
    }

    /// Registers a runner that takes exactly one job.
    pub async fn generate_jit_config(&self, scope: &str, target: &str, name: &str, group: i64, labels: &[String], work_folder: &str) -> Result<JitConfig> {
        let base = runner_endpoint(scope, target)?;
        check_labels(labels)?;
        if group < 1 || labels.is_empty() {
            bail!("a JIT runner needs a runner group and at least one label");
        }
        let body = json!({"name": name, "runner_group_id": group, "labels": labels, "work_folder": work_folder});
        let config: JitConfig = self.send(Method::POST, &format!("{base}/generate-jitconfig"), StatusCode::CREATED, Some(body)).await?;
        if config.encoded.is_empty() || config.runner.id < 1 {
            bail!("GitHub returned an invalid JIT configuration");
        }
        Ok(config)
    }
}
