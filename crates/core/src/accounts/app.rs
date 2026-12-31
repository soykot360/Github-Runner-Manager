use super::{Profiles, legacy};
use crate::githubapi::{App, AppInfo, AppKey, Client, Installation, User};
use crate::state::Account;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Marks a profile that acts as a GitHub App installation.
pub const METHOD_APP: &str = "app";

/// What the OS vault holds for an App profile. The key is kept as base64 DER
/// so it fits Windows Credential Manager's 2560-byte limit.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct AppSecret {
    app_id: i64,
    key: String,
    installation_id: i64,
    account: String,
    /// "Organization" or "User".
    target: String,
}

fn decode(secret: &str) -> Result<(App, AppSecret)> {
    let saved = serde_json::from_str::<AppSecret>(secret).ok().filter(|s| s.app_id > 0 && s.installation_id > 0);
    let saved = saved.context("the saved GitHub App credential is damaged; add the App again")?;
    Ok((App::new(saved.app_id, AppKey::parse(saved.key.as_bytes())?), saved))
}

pub(super) fn client(secret: &str) -> Result<Client> {
    let (app, saved) = decode(secret)?;
    app.installation(saved.installation_id, User { login: saved.account, id: saved.installation_id }, &saved.target)
}

/// Reads an App and where it is installed, to choose one. The key is not saved.
pub async fn app_installations(id: i64, key: &[u8]) -> Result<(AppInfo, Vec<Installation>)> {
    App::new(id, AppKey::parse(key)?).describe().await
}

/// Names an App profile by App and installation account, e.g. "runner-app on
/// octo-org"; github_id holds the installation ID.
fn login(slug: &str, account: &str) -> String {
    format!("{slug} on {account}").trim().into()
}

impl Profiles {
    /// Saves a GitHub App profile acting through one installation, after
    /// checking with GitHub that the key belongs to the App and the
    /// installation exists.
    pub async fn add_app(&self, app_id: i64, key: &[u8], installation: i64) -> Result<Account> {
        let (info, installs) = self.github.app(app_id, key.into()).await?;
        let Some(found) = installs.into_iter().rfind(|i| i.id == installation) else {
            bail!("{} is not installed there; install it on the repository or organization first", info.name);
        };
        if let Some(saved) = self.list()?.iter().find(|a| a.method == METHOD_APP && a.host.is_empty() && a.github_id == installation) {
            bail!("this App installation is already saved as {}", saved.login);
        }
        let account = Account {
            id: Uuid::new_v4().to_string(),
            login: login(&info.slug, &found.account.login),
            github_id: installation,
            method: METHOD_APP.into(),
            ..Default::default()
        };
        let secret = AppSecret {
            app_id,
            key: AppKey::parse(key)?.encode(),
            installation_id: installation,
            account: found.account.login,
            target: found.target,
        };
        self.store(&account, &Zeroizing::new(serde_json::to_string(&secret)?))?;
        Ok(account)
    }

    /// Replaces an App profile's private key after GitHub accepts the new one.
    pub async fn rotate_app_key(&self, id: &str, key: &[u8]) -> Result<()> {
        let account = self.find(id)?;
        if account.method != METHOD_APP {
            bail!("this profile is not a GitHub App");
        }
        legacy(&account)?;
        let (app, mut saved) = decode(&Zeroizing::new(self.vault.get(id)?))?;
        let (_, installs) = self.github.app(app.id, key.into()).await?;
        if !installs.iter().any(|i| i.id == saved.installation_id) {
            bail!("the new key works, but the App is no longer installed where this profile points");
        }
        saved.key = AppKey::parse(key)?.encode();
        self.vault.set(id, &Zeroizing::new(serde_json::to_string(&saved)?))
    }
}
