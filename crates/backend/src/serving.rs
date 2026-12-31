//! Work that lasts as long as the app runs: serving just-in-time jobs, and copies of a runner that follow the waiting jobs.
use crate::runners::client_for;
use crate::{Backend, reply};
use anyhow::{Result, bail};
use ghrunner_core::runners::{self as core, AutoScale, Step};
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Serialize)]
pub(crate) struct Serving {
    /// Set for copies that follow the waiting jobs.
    scale: Option<AutoScale>,
    /// The last thing it told.
    state: String,
    /// Why it ended; empty while it runs or when it was stopped.
    error: String,
    running: bool,
    #[serde(skip)]
    cancel: CancellationToken,
}

impl Backend {
    /// Starts serving a runner of this computer. jobs of 0 means until stopped.
    pub(crate) async fn serve_runner(&self, name: String, account: &str, jobs: i64, scale: Option<AutoScale>) -> Result<Value> {
        let record = core::load_record(&name)?;
        if scale.is_none() && !record.request.jit {
            bail!("{name} is not a JIT runner");
        }
        let client = client_for(account, &record.request.target.host).await?;
        let cancel = CancellationToken::new();
        {
            let mut all = self.serving.lock().unwrap();
            if all.get(&name).is_some_and(|s| s.running) {
                bail!("{name} is already being served");
            }
            all.insert(name.clone(), Serving { scale, state: "Waiting for authorization".into(), error: String::new(), running: true, cancel: cancel.clone() });
        }
        let serving = Arc::clone(&self.serving);
        tokio::spawn(async move {
            let told = |step: Step| {
                if let Some(now) = serving.lock().unwrap().get_mut(&name) {
                    now.state = if step.detail.is_empty() { step.name } else { step.detail };
                }
            };
            let token = core::token_source(move || async move { client.bearer_token().await });
            let ended = match scale {
                Some(want) => core::autoscale_host(&cancel, &name, token, want, &told).await,
                None => core::supervise_jit(&cancel, &name, token, jobs, false, &told).await,
            };
            if let Some(now) = serving.lock().unwrap().get_mut(&name) {
                now.running = false;
                now.state = "Ended".into();
                now.error = ended.err().filter(|_| !cancel.is_cancelled()).map(|e| format!("{e:#}")).unwrap_or_default();
            }
        });
        reply(&*self.serving.lock().unwrap())
    }

    pub(crate) fn stop_serving(&self, name: &str) {
        if let Some(now) = self.serving.lock().unwrap().get_mut(name) {
            now.cancel.cancel();
            now.state = "Stopping".into();
        }
    }
}
