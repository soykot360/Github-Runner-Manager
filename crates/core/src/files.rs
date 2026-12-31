//! Files a person chose: read with a limit, written without replacing.
use anyhow::{Context, Result, bail};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

/// Reads a file that must not be larger than limit.
pub fn read_limited(path: impl AsRef<Path>, limit: usize) -> Result<Vec<u8>> {
    let path = path.as_ref();
    let mut data = vec![];
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    file.take(limit as u64 + 1).read_to_end(&mut data).with_context(|| format!("read {}", path.display()))?;
    if data.len() > limit {
        bail!("file is too large");
    }
    Ok(data)
}

/// Creates a file only the person can read, never replacing one.
pub fn write_new(path: impl AsRef<Path>, data: &[u8]) -> Result<()> {
    let path = path.as_ref();
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path).with_context(|| format!("create {}", path.display()))?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    written.with_context(|| format!("write {}", path.display())).inspect_err(|_| drop(std::fs::remove_file(path)))
}
