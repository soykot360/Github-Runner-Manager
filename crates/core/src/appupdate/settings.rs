//! The app's one settings file: update preferences, the newest release each
//! channel has shown, and whether the Desktop's notifications are off.
use super::{compare, is_prerelease};
use crate::platform::{self, VERSION, lock_file, private_folder};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub channel: String,
    pub hours: u32,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Seen {
    tag: String,
    commit: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    channel: String,
    hours: u32,
    highest: BTreeMap<String, Seen>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    mute_alerts: bool,
    /// Other computers whose runners are watched too: the SSH address and the name shown for it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    watched: BTreeMap<String, String>,
}

pub async fn preferences() -> Result<Preferences> {
    Store::open()?.preferences(VERSION).await
}

pub async fn set_preferences(preferences: Preferences) -> Result<()> {
    Store::open()?.set_preferences(preferences).await
}

/// Whether the person turned the Desktop's notifications off.
pub async fn alerts_muted() -> Result<bool> {
    Store::open()?.modify(|s| Ok((s.mute_alerts, false))).await
}

pub async fn mute_alerts(mute: bool) -> Result<()> {
    Store::open()?.modify(|s| Ok(((), std::mem::replace(&mut s.mute_alerts, mute) != mute))).await
}

pub async fn watched() -> Result<BTreeMap<String, String>> {
    Store::open()?.modify(|s| Ok((s.watched.clone(), false))).await
}

pub async fn set_watched(computers: BTreeMap<String, String>) -> Result<()> {
    Store::open()?.modify(|s| Ok(((), std::mem::replace(&mut s.watched, computers.clone()) != computers))).await
}

pub struct Store(pub PathBuf);

impl Store {
    pub fn open() -> Result<Store> {
        #[cfg(target_os = "linux")]
        if rustix::process::geteuid().is_root() {
            return Store::at("/var/lib/github-runner-manager/updates".into());
        }
        Store::at(platform::app_dir()?.join("updates"))
    }

    pub fn at(folder: PathBuf) -> Result<Store> {
        private_folder(&folder, "updates require a private settings directory")?;
        Ok(Store(folder))
    }

    /// The person's choice, or the channel that fits the installed version.
    pub async fn preferences(&self, installed: &str) -> Result<Preferences> {
        let mut chosen = self.modify(|s| Ok((Preferences { channel: s.channel.clone(), hours: s.hours }, false))).await?;
        if chosen.channel.is_empty() {
            // Never chosen: a beta would find no updates on the stable channel.
            chosen.channel = if is_prerelease(&format!("v{installed}")) { "beta" } else { "stable" }.into();
        }
        Ok(chosen)
    }

    pub async fn set_preferences(&self, chosen: Preferences) -> Result<()> {
        if !matches!(chosen.channel.as_str(), "stable" | "beta") || !matches!(chosen.hours, 0 | 6 | 24) {
            bail!("select stable or beta and a 0, 6 or 24 hour interval");
        }
        self.modify(|s| {
            (s.channel, s.hours) = (chosen.channel, chosen.hours);
            Ok(((), true))
        })
        .await
    }

    pub async fn remember(&self, channel: &str, tag: &str, commit: &str) -> Result<()> {
        self.modify(|s| {
            let seen = s.highest.entry(channel.into()).or_default();
            match compare(tag, &seen.tag) {
                Ordering::Greater => *seen = Seen { tag: tag.into(), commit: commit.into() },
                Ordering::Equal if seen.commit == commit => return Ok(((), false)),
                _ => bail!("release is older than or conflicts with a previously verified update"),
            }
            Ok(((), true))
        })
        .await
    }

    pub async fn check_replay(&self, channel: &str, current: &str) -> Result<()> {
        self.modify(|s| {
            if s.highest.get(channel).is_some_and(|seen| compare(&seen.tag, current).is_gt()) {
                bail!("previously verified update is missing from the release feed");
            }
            Ok(((), false))
        })
        .await
    }

    /// change says whether the settings must be saved.
    async fn modify<T>(&self, change: impl FnOnce(&mut Settings) -> Result<(T, bool)>) -> Result<T> {
        let Some(_lock) = lock_file(&self.0.join("preferences.lock"), Duration::from_secs(5)).await? else {
            bail!("update preferences are locked");
        };
        let path = self.0.join("preferences.json");
        let mut settings = match fs_err::read(&path) {
            Ok(data) => crate::json::decode(&data)?,
            Err(e) if e.kind() == ErrorKind::NotFound => Settings::default(),
            Err(e) => return Err(e.into()),
        };
        let (answer, changed) = change(&mut settings)?;
        if changed {
            let mut file = tempfile::Builder::new().prefix(".preferences-").tempfile_in(&self.0)?;
            let mut data = crate::json::encode(&settings)?;
            data.push(b'\n');
            file.write_all(&data)?;
            file.persist(path)?;
        }
        Ok(answer)
    }
}
