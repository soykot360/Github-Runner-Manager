//! Reports several failures as one error.
use anyhow::{Result, anyhow};

/// Every result was good, or an error that names each failure on its own line.
pub fn join(results: impl IntoIterator<Item = Result<()>>) -> Result<()> {
    let mut failures: Vec<_> = results.into_iter().filter_map(Result::err).collect();
    match failures.len() {
        0 => Ok(()),
        1 => Err(failures.remove(0)), // unchanged, so callers can still tell what it was
        _ => Err(anyhow!(failures.iter().map(|e| format!("{e:#}")).collect::<Vec<_>>().join("\n"))),
    }
}
