//! Blocking work inside async code, and the other way round.
use anyhow::Result;
use std::fmt;
use std::time::Duration;
use tokio::runtime::{Builder, Handle};
use tokio_util::sync::CancellationToken;

/// The person or caller stopped the operation.
#[derive(Debug)]
pub struct Cancelled;

impl fmt::Display for Cancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("context canceled")
    }
}

impl std::error::Error for Cancelled {}

/// Runs work on a thread that may block. When the caller stops waiting, the
/// token is cancelled so the work can stop and clean up after itself.
pub async fn blocking<T: Send + 'static>(work: impl FnOnce(&CancellationToken) -> Result<T> + Send + 'static) -> Result<T> {
    let token = CancellationToken::new();
    let _stop = token.clone().drop_guard();
    tokio::task::spawn_blocking(move || work(&token)).await?
}

pub fn check(token: &CancellationToken) -> Result<()> {
    if token.is_cancelled() {
        return Err(Cancelled.into());
    }
    Ok(())
}

/// Finishes async work on a thread that may block, or stops it when cancelled.
pub fn wait<T>(token: &CancellationToken, work: impl Future<Output = Result<T>>) -> Result<T> {
    let work = until(token, work);
    match Handle::try_current() {
        Ok(runtime) => runtime.block_on(work),
        Err(_) => Builder::new_current_thread().enable_all().build()?.block_on(work),
    }
}

/// Sleeps on a thread that may block; an error means it was cancelled.
pub fn pause(token: &CancellationToken, time: Duration) -> Result<()> {
    let step = Duration::from_millis(50);
    let mut left = time;
    while !left.is_zero() {
        check(token)?;
        std::thread::sleep(left.min(step));
        left = left.saturating_sub(step);
    }
    check(token)
}

/// Async work, or an error as soon as it is cancelled.
pub async fn until<T>(token: &CancellationToken, work: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::select! {
        biased;
        () = token.cancelled() => Err(Cancelled.into()),
        result = work => result,
    }
}
