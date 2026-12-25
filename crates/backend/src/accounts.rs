//! GitHub accounts, which stay on this computer.
use crate::{Backend, Backup, Choice, blocking, reply, within};
use anyhow::{Result, anyhow, bail};
use ghrunner_core::accounts::{Profiles, app_installations, start_device};
use ghrunner_core::errors::join;
use ghrunner_core::githubapi::{AppKey, Client, runner_endpoint};
use serde_json::{Value, json};
use std::path::Path;
use zeroize::Zeroizing;

/// Runs work with the saved accounts and closes them again.
pub async fn with<T>(work: impl AsyncFnOnce(&Profiles) -> Result<T>) -> Result<T> {
    let profiles = Profiles::open().await?;
    let result = work(&profiles).await;
    match (result, profiles.close()) {
        (Ok(value), closed) => closed.map(|()| value),
        (Err(e), closed) => Err(join([Err(e), closed]).expect_err("the first one failed")),
    }
}

pub async fn client(id: &str) -> Result<Client> {
    with(async |p| p.client(id).await).await
}

/// Checks what the window asks to list, before an account is opened for it.
pub fn inventory_endpoint(kind: &str, scope: &str, target: &str) -> Result<String> {
    match kind {
        "repositories" | "organizations" => Ok(String::new()),
        "runners" => runner_endpoint(scope, target),
        _ => bail!("invalid GitHub inventory view"),
    }
}

pub async fn inventory(id: &str, kind: &str, endpoint: &str) -> Result<Vec<Value>> {
    let client = client(id).await?;
    match kind {
        "repositories" => client.repositories().await,
        "organizations" => client.organizations().await,
        _ => client.list(endpoint, true).await,
    }
}

impl Backend {
    pub(crate) async fn profile_backup(&self, passphrase: Zeroizing<String>, restore: bool) -> Result<Value> {
        let choice = if restore { Choice::Open(Backup::Profiles) } else { Choice::Save(Backup::Profiles) };
        let Some(path) = self.choose(choice).await? else {
            return Ok(json!({"path": "", "restored_profiles": 0}));
        };
        with(async |p| {
            let restored = if restore { p.restore(&path, passphrase.as_bytes())? } else { p.backup(&path, passphrase.as_bytes()).map(|()| 0)? };
            Ok(json!({"path": path, "restored_profiles": restored}))
        })
        .await
    }

    pub(crate) async fn choose_app_key(&self) -> Result<Value> {
        let Some(path) = self.choose(Choice::AppKey).await? else {
            return Ok(json!({"name": ""}));
        };
        let file = path.clone();
        let key = blocking(move || read_app_key(&file)).await?;
        *self.app_key.lock().unwrap() = Some(key);
        Ok(json!({"name": path.file_name().unwrap_or_default().to_string_lossy()}))
    }

    pub(crate) fn forget_app_key(&self) {
        *self.app_key.lock().unwrap() = None;
    }

    fn chosen_key(&self) -> Result<Zeroizing<Vec<u8>>> {
        self.app_key.lock().unwrap().clone().ok_or_else(|| anyhow!("choose the App's private key file first"))
    }

    pub(crate) async fn app_installations(&self, app: i64) -> Result<Value> {
        let key = self.chosen_key()?;
        let (app, installations) = within(30, app_installations(app, &key)).await?;
        Ok(json!({"app": app, "installations": installations}))
    }

    pub(crate) async fn add_app(&self, app: i64, installation: i64) -> Result<Value> {
        let key = self.chosen_key()?;
        let account = with(async |p| p.add_app(app, &key, installation).await).await?;
        self.forget_app_key();
        reply(account)
    }

    pub(crate) async fn rotate_app_key(&self, id: &str) -> Result<Value> {
        let key = self.chosen_key()?;
        with(async |p| p.rotate_app_key(id, &key).await).await?;
        self.forget_app_key();
        Ok(Value::Null)
    }

    pub(crate) async fn start_browser(&self, private_repos: bool) -> Result<Value> {
        let session = start_device(private_repos).await?;
        let prompt = reply(&session.prompt)?;
        *self.device.lock().unwrap() = Some(session);
        Ok(prompt)
    }

    pub(crate) async fn finish_browser(&self, id: &str) -> Result<Value> {
        let session = self.device.lock().unwrap().take_if(|s| s.prompt.id == id);
        let session = session.ok_or_else(|| anyhow!("authorization session has expired or was replaced. Start again"))?;
        let token = Zeroizing::new(session.wait().await?);
        with(async |p| reply(p.add(&token).await?)).await
    }
}

fn read_app_key(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    const WRONG: &str = "choose the App's .pem private key file";
    if !std::fs::metadata(path)?.is_file() {
        bail!(WRONG);
    }
    let key = Zeroizing::new(ghrunner_core::files::read_limited(path, 16 << 10).map_err(|e| if e.is::<std::io::Error>() { e } else { anyhow!(WRONG) })?);
    AppKey::parse(&key)?;
    Ok(key)
}
