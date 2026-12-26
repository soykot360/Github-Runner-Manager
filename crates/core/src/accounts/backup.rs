use super::gh::valid_selection;
use super::{METHOD_APP, Profiles, SecretMissing, name_valid};
use crate::githubapi::legacy_host;
use crate::state::Account;
use crate::vault::{check_passphrase, open, passphrase_key, seal};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use uuid::Uuid;
use zeroize::Zeroizing;

const MAGIC: &[u8] = b"GRMBACK1";
const HEADER: usize = MAGIC.len() + 16;
const MAX_SIZE: usize = 4 << 20;
/// What encryption adds: the nonce and the tag.
const SEALED: usize = 28;
const MAX_PROFILES: usize = 10000;

impl Profiles {
    /// Saves the profiles without their credentials, encrypted with a passphrase.
    pub fn backup(&self, path: &Path, passphrase: &[u8]) -> Result<()> {
        check_passphrase(passphrase)?;
        let profiles = self.list()?;
        validate(&profiles)?;
        let plain = Zeroizing::new(serde_json::to_vec(&profiles)?);
        if plain.len() > MAX_SIZE - HEADER - SEALED {
            bail!("profile backup exceeds the size limit");
        }
        let mut data = MAGIC.to_vec();
        data.resize(HEADER, 0);
        getrandom::fill(&mut data[MAGIC.len()..])?;
        let key = Zeroizing::new(passphrase_key(passphrase, &data[MAGIC.len()..])?);
        let sealed = seal(&key[..], &plain, &data)?;
        data.extend(sealed);
        write_new(path, &data)
    }

    /// Adds the profiles of a backup that are not here yet and returns how many.
    pub fn restore(&self, path: &Path, passphrase: &[u8]) -> Result<usize> {
        check_passphrase(passphrase)?;
        let data = read(path)?;
        if data.len() < HEADER + SEALED || !data.starts_with(MAGIC) {
            bail!("invalid or unsupported profile backup");
        }
        let (header, sealed) = data.split_at(HEADER);
        let key = Zeroizing::new(passphrase_key(passphrase, &header[MAGIC.len()..])?);
        let plain = Zeroizing::new(open(&key[..], sealed, header).map_err(|_| anyhow!("backup authentication failed"))?);
        let profiles = parse(&plain).context("invalid profile backup contents")?;
        validate(&profiles)?;
        self.restore_profiles(profiles)
    }

    fn restore_profiles(&self, profiles: Vec<Account>) -> Result<usize> {
        let current: HashMap<String, Account> = self.list()?.into_iter().map(|a| (a.id.clone(), a)).collect();
        let mut add = Vec::new();
        for profile in profiles {
            if let Some(known) = current.get(&profile.id) {
                if (known.github_id, &known.host, &known.method) != (profile.github_id, &profile.host, &profile.method) {
                    bail!("a backup profile conflicts with an existing GitHub identity");
                }
                continue;
            }
            match self.vault.get(&profile.id) {
                Err(e) if e.is::<SecretMissing>() => add.push(profile),
                Err(e) => return Err(e),
                Ok(_) => bail!("a backup profile conflicts with an existing vault entry"),
            }
        }
        if !add.is_empty() {
            self.db.add_accounts(&add)?;
        }
        Ok(add.len())
    }
}

/// None unless the data is a list of profiles with no field this version does not know.
fn parse(plain: &[u8]) -> Option<Vec<Account>> {
    const FIELDS: [&str; 7] = ["id", "login", "github_id", "host", "method", "display_name", "default"];
    let mut value: Value = serde_json::from_slice(plain).ok()?;
    let known = |item: &Value| item.as_object().is_some_and(|o| o.keys().all(|k| FIELDS.contains(&k.as_str())));
    if !value.as_array()?.iter().all(known) {
        return None;
    }
    crate::json::drop_nulls(&mut value);
    serde_json::from_value(value).ok()
}

fn validate(profiles: &[Account]) -> Result<()> {
    if profiles.len() > MAX_PROFILES {
        bail!("too many profiles in backup");
    }
    let mut seen = HashSet::new();
    for profile in profiles {
        let canonical = Uuid::parse_str(&profile.id).is_ok_and(|id| id.to_string() == profile.id);
        if !canonical || profile.github_id <= 0 || profile.login.trim().is_empty() || profile.login.len() > 100 || profile.login.contains(['\0', '\r', '\n']) {
            bail!("backup contains an invalid profile");
        }
        if !name_valid(&profile.display_name) {
            bail!("backup contains an invalid local profile name");
        }
        if !valid_provider(profile) {
            bail!("backup contains an invalid account provider");
        }
        if !seen.insert(&profile.id) {
            bail!("backup contains a duplicate profile ID");
        }
    }
    Ok(())
}

/// Accepts the profile kinds this version restores: GitHub CLI sessions,
/// personal access tokens and GitHub App installations, on github.com (""), or
/// on an Enterprise host saved by an older version, which is restored under
/// its original identity and refused when used (see legacy).
pub(super) fn valid_provider(profile: &Account) -> bool {
    match profile.method.as_str() {
        "gh" => valid_selection(&profile.host, &profile.login),
        "" | METHOD_APP => profile.host.is_empty() || legacy_host(&profile.host),
        _ => false,
    }
}

/// Publishes the complete file without replacing an existing one.
fn write_new(path: &Path, data: &[u8]) -> Result<()> {
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut file = tempfile::Builder::new().prefix(".runner-manager-backup-").tempfile_in(folder)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path).map_err(|e| anyhow!(e.error).context(path.display().to_string()))?;
    Ok(())
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let info = fs::symlink_metadata(path).with_context(|| path.display().to_string())?;
    if !info.is_file() || info.len() > MAX_SIZE as u64 {
        bail!("backup must be a regular file within the size limit");
    }
    let file = File::open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file.metadata()?;
        if (opened.dev(), opened.ino()) != (info.dev(), info.ino()) {
            bail!("backup changed when opened");
        }
    }
    let mut data = Vec::new();
    match file.take(MAX_SIZE as u64 + 1).read_to_end(&mut data) {
        Ok(size) if size <= MAX_SIZE => Ok(data),
        _ => bail!("unable to read backup within the size limit"),
    }
}
