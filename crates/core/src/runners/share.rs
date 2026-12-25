//! Every runner of a version carries the same ~650 MB of GitHub's runner
//! files. On Linux each regular file under bin and externals becomes a hard
//! link to one copy per version under <base>/packages. Root owns that copy and
//! nobody can write it, so one runner's jobs cannot change another runner's
//! software. Each runner still owns its folders, so GitHub's self-update can
//! rename and delete entries there without touching the shared copy. Sharing
//! happens only in a freshly staged, root-only tree, never in a runner's live
//! folder.
use super::lifecycle::SWAPPED;
use super::paths::join;
use super::record::wait_lock;
use super::request::base;
use anyhow::{Context, Result, bail};
use std::fs::Metadata;
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::Path;
use tokio_util::sync::CancellationToken;

const SUFFIX: &str = ".share";

pub(super) fn packages_dir() -> String {
    join(&base(), "packages")
}

fn private_dirs(path: &str) -> io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path)
}

/// Calls visit for every file, link and folder below root, folders after what
/// they hold. A missing root holds nothing.
pub(super) fn walk(root: &str, visit: &mut dyn FnMut(&str, &Metadata) -> Result<()>) -> Result<()> {
    walk_any(root.as_ref(), &mut |path, info| visit(path.to_str().with_context(|| format!("{}: the name is not valid text", path.display()))?, info))
}

/// The same, for folders that may hold names of any bytes.
pub(super) fn walk_any(root: &Path, visit: &mut dyn FnMut(&Path, &Metadata) -> Result<()>) -> Result<()> {
    let entries = match fs_err::read_dir(root) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let path = entry?.path();
        let info = match fs_err::symlink_metadata(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => continue, // deleted meanwhile
            info => info?,
        };
        if info.is_dir() {
            walk_any(&path, visit)?;
        }
        visit(&path, &info)?;
    }
    Ok(())
}

/// Links the regular files under dir/bin and dir/externals to the shared copy
/// of version, adding to that copy the files it lacks. A file that differs
/// from the shared one, or sits on another file system, stays a private copy.
pub(super) fn share_runner_files(cancel: &CancellationToken, dir: &str, version: &str) -> Result<()> {
    if ["", ".", ".."].contains(&version) || version.contains(['/', '\\']) {
        bail!("invalid runner version {version:?}");
    }
    let _lock = wait_lock(cancel, "packages.lock")?;
    private_dirs(&packages_dir())?;
    let store = join(&packages_dir(), version);
    for top in SWAPPED {
        walk(&join(dir, top), &mut |path, info| {
            if !info.is_file() {
                return Ok(());
            }
            if path.ends_with(SUFFIX) {
                return Ok(fs_err::remove_file(path)?); // left by an interrupted run
            }
            share_file(path, &format!("{store}{}", &path[dir.len()..]))
        })
        .with_context(|| format!("sharing runner {version} files"))?;
    }
    Ok(())
}

/// Makes path a hard link to shared, or makes path's file the shared one when
/// there is none yet. Neither copy may be written afterwards.
pub(super) fn share_file(path: &str, shared: &str) -> Result<()> {
    let info = fs_err::symlink_metadata(path)?;
    let mode = if info.mode() & 0o100 != 0 { 0o555 } else { 0o444 };
    match fs_err::symlink_metadata(shared) {
        Ok(existing) => {
            let linked = (existing.dev(), existing.ino()) == (info.dev(), info.ino());
            if linked || !existing.is_file() || existing.mode() & 0o777 != mode || existing.len() != info.len() || !same_content(path, shared)? {
                return Ok(());
            }
            link_over(shared, path)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            private_dirs(&super::paths::dir(shared))?;
            fs_err::set_permissions(path, PermissionsExt::from_mode(mode))?;
            link_over(path, shared)
        }
        Err(e) => Err(e.into()),
    }
}

/// Replaces dst with a hard link to src in one step. When no link can be made
/// it leaves dst as it is.
fn link_over(src: &str, dst: &str) -> Result<()> {
    let link = format!("{dst}{SUFFIX}");
    let _ = std::fs::remove_file(&link); // left by an interrupted run
    match fs_err::hard_link(src, &link) {
        // Another file system, or too many links: dst keeps its own copy.
        Err(e) if matches!(e.kind(), ErrorKind::CrossesDevices | ErrorKind::TooManyLinks) => return Ok(()),
        linked => linked?,
    }
    fs_err::rename(&link, dst).inspect_err(|_| {
        let _ = std::fs::remove_file(&link);
    })?;
    Ok(())
}

fn same_content(a: &str, b: &str) -> Result<bool> {
    let (mut a, mut b) = (fs_err::File::open(a)?, fs_err::File::open(b)?);
    let (mut from_a, mut from_b) = (Vec::new(), Vec::new());
    loop {
        for (file, buffer) in [(&mut a, &mut from_a), (&mut b, &mut from_b)] {
            buffer.clear();
            file.take(64 << 10).read_to_end(buffer)?;
        }
        if from_a != from_b {
            return Ok(false);
        }
        if from_a.is_empty() {
            return Ok(true);
        }
    }
}

/// Deletes shared files no runner links to any more, then the folders that
/// leaves empty.
pub(super) fn prune_shared_files(cancel: &CancellationToken) -> Result<()> {
    let _lock = wait_lock(cancel, "packages.lock")?;
    walk(&packages_dir(), &mut |path, info| {
        if info.is_dir() {
            let _ = std::fs::remove_dir(path); // fails, as it should, while the folder holds files
        } else if links(path) == 1 {
            fs_err::remove_file(path)?;
        }
        Ok(())
    })
}

/// The number of hard links to the regular file at path, or 0.
pub(super) fn links(path: impl AsRef<Path>) -> u64 {
    std::fs::symlink_metadata(path).ok().filter(Metadata::is_file).map_or(0, |i| i.nlink())
}
