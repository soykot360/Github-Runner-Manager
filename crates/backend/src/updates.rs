//! Updates of the app itself, and what the Desktop does while its window is closed.
use crate::{Backend, Choice, blocking, reply};
use anyhow::{Result, bail};
use ghrunner_core::appupdate::{self, Update};
use ghrunner_core::platform::VERSION;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

/// The release channel chosen here. It applies to every computer.
pub async fn channel() -> Result<String> {
    Ok(appupdate::preferences().await?.channel)
}

/// Checks the release again and installs the one that was reviewed. The
/// Desktop starts its new version; the window then closes this one.
pub async fn install(cancel: &CancellationToken, product: &str, channel: &str, version: &str, source: &str, digest: &str) -> Result<Update> {
    let found = appupdate::check(VERSION, channel, product).await?;
    if !found.matches_reviewed(version, source, digest) {
        bail!("the available update changed; check for updates again before installing");
    }
    appupdate::install(cancel, found, product).await
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Background {
    /// Tell about new problems of this computer's runners.
    pub notify: bool,
    /// Open in the background when the person signs in.
    pub at_login: bool,
}

impl Backend {
    /// Downloads and verifies the current release, or verifies a file.
    pub(crate) async fn update_package(&self, download: bool) -> Result<Value> {
        let Some(path) = self.choose(if download { Choice::DownloadFolder } else { Choice::Package }).await? else {
            return reply(Update::default());
        };
        if !download {
            return reply(appupdate::verify_package(VERSION, &channel().await?, "desktop", &path).await?);
        }
        let found = appupdate::check(VERSION, &channel().await?, "desktop").await?;
        reply(if found.artifact.is_none() { found } else { appupdate::download(found, &path).await? })
    }

    pub(crate) async fn background(&self) -> Result<Value> {
        let shell = self.shell.clone();
        let notify = !appupdate::alerts_muted().await?;
        reply(Background { notify, at_login: blocking(move || shell.at_login()).await? })
    }

    pub(crate) async fn set_background(&self, want: Background) -> Result<Value> {
        appupdate::mute_alerts(!want.notify).await?;
        let shell = self.shell.clone();
        blocking(move || if shell.at_login()? == want.at_login { Ok(()) } else { shell.set_at_login(want.at_login) }).await?;
        Ok(Value::Null)
    }
}
