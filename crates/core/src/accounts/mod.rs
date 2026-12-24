//! Local GitHub Cloud profiles and their vault references.
mod app;
mod backup;
mod device;
mod gh;
mod keychain;

pub use app::{METHOD_APP, app_installations};
pub use device::{DevicePrompt, DeviceSession, device_configured, start_device};
pub use gh::{CliSession, cli_sessions};

use crate::errors::join;
use crate::githubapi::{AppInfo, Client, Installation, User, removed_host};
use crate::platform;
use crate::state::{Account, Db};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use keychain::Native;
use regex::Regex;
use std::fmt;
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use uuid::Uuid;
use zeroize::Zeroizing;

const SERVICE: &str = "io.github.soykot360.github-runner-manager";
const KEY: &str = "state-key-v1";
/// A new key while the database is re-keyed.
const PENDING_KEY: &str = "state-key-v1-pending";

#[derive(Debug)]
pub struct SecretMissing;

impl fmt::Display for SecretMissing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("credential missing from OS vault")
    }
}

impl std::error::Error for SecretMissing {}

/// Treats a secret that is already gone as success.
fn gone(result: Result<()>) -> Result<()> {
    match result {
        Err(e) if e.is::<SecretMissing>() => Ok(()),
        other => other,
    }
}

trait Vault: Send + Sync {
    fn get(&self, id: &str) -> Result<String>;
    fn set(&self, id: &str, secret: &str) -> Result<()>;
    fn delete(&self, id: &str) -> Result<()>;
}

type Answer<T> = Pin<Box<dyn Future<Output = Result<T>> + Send>>;

/// What saving an account asks GitHub; tests answer in its place.
trait Identity: Send + Sync {
    fn user(&self, token: String) -> Answer<User>;
    fn app(&self, id: i64, key: Vec<u8>) -> Answer<(AppInfo, Vec<Installation>)>;
}

struct GitHub;

impl Identity for GitHub {
    fn user(&self, token: String) -> Answer<User> {
        Box::pin(async move { Client::new(&token)?.get("/user").await })
    }

    fn app(&self, id: i64, key: Vec<u8>) -> Answer<(AppInfo, Vec<Installation>)> {
        Box::pin(async move { app_installations(id, &key).await })
    }
}

pub struct Profiles {
    db: Db,
    vault: Box<dyn Vault>,
    github: Box<dyn Identity>,
    /// Held while the profiles are open.
    _lock: File,
}

impl Profiles {
    pub async fn open() -> Result<Profiles> {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| cfg!(windows) && p.is_absolute());
        let root = match local {
            Some(dir) => dir,
            None => platform::config_dir()?,
        };
        Profiles::open_in(&root.join("GitHubRunnerManager"), Box::new(Native::new(SERVICE)), Box::new(GitHub)).await
    }

    async fn open_in(dir: &Path, vault: Box<dyn Vault>, github: Box<dyn Identity>) -> Result<Profiles> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(dir)?;
        let info = fs::symlink_metadata(dir)?;
        #[cfg(unix)]
        let private = std::os::unix::fs::PermissionsExt::mode(&info.permissions()) & 0o077 == 0;
        #[cfg(not(unix))]
        let private = true;
        if !info.is_dir() || !private {
            bail!("account state requires a private directory");
        }
        let lock = lock(&dir.join("state.lock")).await?;
        let db = open_database(&dir.join("state.db"), &*vault)?;
        Ok(Profiles { db, vault, github, _lock: lock })
    }

    /// Re-encrypts the account database with a new key from the OS random
    /// source and replaces the key in the OS vault. An interruption at any
    /// point leaves a key that opens the database.
    pub fn rotate_key(&self) -> Result<()> {
        let key = new_key()?;
        let encoded = Zeroizing::new(STANDARD_NO_PAD.encode(&key[..]));
        self.vault.set(PENDING_KEY, &encoded)?;
        if let Err(e) = self.db.rekey(&key[..]) {
            return join([Err(e), self.vault.delete(PENDING_KEY)]);
        }
        self.vault.set(KEY, &encoded)?; // until this works, the pending key still opens the database
        self.vault.delete(PENDING_KEY)
    }

    pub fn close(self) -> Result<()> {
        self.db.close()
    }

    /// Saves a personal access token for github.com.
    pub async fn add(&self, token: &str) -> Result<Account> {
        let user = self.github.user(token.into()).await?;
        let account = Account { id: Uuid::new_v4().to_string(), login: user.login, github_id: user.id, ..Default::default() };
        self.store(&account, token)?;
        Ok(account)
    }

    /// Saves a new profile and its secret together, leaving neither behind on failure.
    fn store(&self, account: &Account, secret: &str) -> Result<()> {
        self.db.add_account(account)?;
        let Err(e) = self.vault.set(&account.id, secret) else { return Ok(()) };
        // Keep the profile if vault cleanup fails so removal can be retried.
        match gone(self.vault.delete(&account.id)) {
            Ok(()) => join([Err(e), self.db.remove_account(&account.id)]),
            failed => join([Err(e), failed]),
        }
    }

    pub fn check_state(&self) -> Result<()> {
        self.db.check()
    }

    pub fn list(&self) -> Result<Vec<Account>> {
        self.db.accounts()
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if !name_valid(name) {
            bail!("use up to 80 characters without control characters for the profile name");
        }
        self.db.rename_account(id, name)
    }

    pub fn set_default(&self, id: &str) -> Result<()> {
        self.db.set_default_account(id)
    }

    /// The default profile's ID, or nothing.
    pub fn default_id(&self) -> Result<String> {
        Ok(self.list()?.into_iter().find(|a| a.is_default).map(|a| a.id).unwrap_or_default())
    }

    fn find(&self, id: &str) -> Result<Account> {
        self.list()?.into_iter().find(|a| a.id == id).context("account profile not found")
    }

    pub fn token(&self, id: &str) -> Result<String> {
        if self.find(id)?.method == METHOD_APP {
            bail!("a GitHub App profile has no fixed token; it requests short-lived installation tokens");
        }
        self.vault.get(id)
    }

    /// Resolves the profile's credential using its original provider.
    pub async fn client(&self, id: &str) -> Result<Client> {
        let account = self.find(id)?;
        legacy(&account)?;
        if account.method == "gh" {
            let client = gh::client(&account.login).await?;
            if client.get::<User>("/user").await?.id != account.github_id {
                bail!("GitHub CLI session no longer belongs to this profile. Reconnect the intended account");
            }
            return Ok(client);
        }
        let secret = Zeroizing::new(self.vault.get(id)?);
        if account.method == METHOD_APP { app::client(&secret) } else { Client::new(&secret) }
    }

    pub async fn rotate(&self, id: &str, token: &str) -> Result<()> {
        let account = self.find(id)?;
        legacy(&account)?;
        match account.method.as_str() {
            "gh" => bail!("sign in again with GitHub CLI, then refresh this connection"),
            METHOD_APP => bail!("replace the GitHub App key with RotateAppKey"),
            _ => {}
        }
        if self.github.user(token.into()).await?.id != account.github_id {
            bail!("credential belongs to a different GitHub identity");
        }
        self.vault.set(id, token)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        if self.find(id)?.method != "gh" {
            gone(self.vault.delete(id))?;
        }
        self.db.remove_account(id)
    }
}

/// Explains why a profile saved by a version that managed GitHub Enterprise
/// cannot be used: it belongs to an Enterprise host. The profile and its
/// credential stay saved under their original identity until removed.
pub fn legacy(account: &Account) -> Result<()> {
    if matches!(account.host.as_str(), "" | "github.com") {
        return Ok(());
    }
    let (login, id, reason) = (&account.login, &account.id, removed_host(&account.host));
    bail!("account {login}: {reason}; keep it for an older version, or remove it with ghrunner account remove {id}")
}

pub fn name_valid(name: &str) -> bool {
    static HIDDEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}]").unwrap());
    name.chars().count() <= 80 && !HIDDEN.is_match(name)
}

/// Waits up to five seconds for another process to finish with the accounts.
async fn lock(path: &Path) -> Result<File> {
    let mut options = File::options();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path).context("lock account state")?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::Error(e)) => return Err(anyhow!(e).context("lock account state")),
            Err(TryLockError::WouldBlock) if Instant::now() >= deadline => bail!("account state is locked by another process"),
            Err(TryLockError::WouldBlock) => tokio::time::sleep(Duration::from_millis(25)).await,
        }
    }
}

fn new_key() -> Result<Zeroizing<[u8; 32]>> {
    let mut key = Zeroizing::new([0; 32]);
    getrandom::fill(&mut key[..])?;
    Ok(key)
}

fn open_database(path: &Path, vault: &dyn Vault) -> Result<Db> {
    let db = open_with_key(path, vault, KEY);
    let pending = match vault.get(PENDING_KEY) {
        Ok(key) => Zeroizing::new(key),
        Err(e) if e.is::<SecretMissing>() => return db,
        Err(e) => return Err(join([db.map(drop), Err(e)]).unwrap_err()),
    };
    match db {
        // A rotation stopped before re-keying: the current key still opens it.
        Ok(db) => vault.delete(PENDING_KEY).map(|()| db),
        // A rotation stopped after re-keying: finish it with the new key.
        Err(e) => {
            let db = open_with_key(path, vault, PENDING_KEY).map_err(|_| e)?;
            join([vault.set(KEY, &pending), vault.delete(PENDING_KEY)])?;
            Ok(db)
        }
    }
}

fn open_with_key(path: &Path, vault: &dyn Vault, name: &str) -> Result<Db> {
    let encoded = match vault.get(name) {
        Ok(encoded) => Zeroizing::new(encoded),
        Err(e) if e.is::<SecretMissing>() => {
            if fs::symlink_metadata(path).is_ok() {
                bail!("existing encrypted database has no key in the OS vault");
            }
            let key = new_key()?;
            vault.set(KEY, &Zeroizing::new(STANDARD_NO_PAD.encode(&key[..])))?;
            return Db::open(path, &key[..]);
        }
        Err(e) => return Err(e),
    };
    let key = STANDARD_NO_PAD.decode(encoded.as_bytes()).map(Zeroizing::new).map_err(|_| anyhow!("OS vault contains an invalid database key"))?;
    Db::open(path, &key)
}

#[cfg(test)]
mod tests;
