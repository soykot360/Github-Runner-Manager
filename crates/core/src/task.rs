//! Blocking work inside async code.
use anyhow::Result;
use tokio_util::sync::CancellationToken;

/// Runs work on a thread that may block. When the caller stops waiting, the
/// token is cancelled so the work can stop and clean up after itself.
pub async fn blocking<T: Send + 'static>(work: impl FnOnce(&CancellationToken) -> Result<T> + Send + 'static) -> Result<T> {
    let token = CancellationToken::new();
    let _stop = token.clone().drop_guard();
    tokio::task::spawn_blocking(move || work(&token)).await?
}

pub fn check(token: &CancellationToken) -> Result<()> {
    if token.is_cancelled() {
        anyhow::bail!("context canceled");
    }
    Ok(())
}
