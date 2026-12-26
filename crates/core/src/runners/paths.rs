//! Paths as text, because journals, reviews and service files hold them so.
use std::io;
use std::path::{Path, PathBuf};

pub const SEPARATOR: char = std::path::MAIN_SEPARATOR;

pub fn join(folder: &str, name: &str) -> String {
    let mut path = folder.to_owned();
    if !path.ends_with(SEPARATOR) {
        path.push(SEPARATOR);
    }
    path.push_str(name);
    path
}

/// The folder a clean path is in; a root is its own parent.
pub fn dir(path: &str) -> String {
    Path::new(path).parent().map_or_else(|| path.to_owned(), |p| p.to_string_lossy().into_owned())
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(SEPARATOR).next().unwrap_or(path)
}

/// Absolute, with no ".", "..", doubled or trailing separators.
pub fn is_clean(path: &str) -> bool {
    let p = Path::new(path);
    p.is_absolute() && !p.components().any(|c| c == std::path::Component::ParentDir) && p.components().collect::<PathBuf>().as_os_str() == path
}

/// Follows every link.
pub fn resolve(path: &str) -> io::Result<String> {
    let real = fs_err::canonicalize(path)?;
    let real = real.into_os_string().into_string().map_err(|_| io::Error::new(io::ErrorKind::InvalidData, format!("{path}: the path is not valid text")))?;
    // Windows answers in its \\?\ form, which other programs do not accept.
    Ok(match real.strip_prefix(r"\\?\") {
        Some(plain) if cfg!(windows) && plain.as_bytes().get(1) == Some(&b':') => plain.to_owned(),
        _ => real,
    })
}

/// Whether path is root or lies below it.
pub fn within(path: &str, root: &str) -> bool {
    if super::native::same_path(path, root) {
        return true;
    }
    let root = if root.ends_with(SEPARATOR) { root.to_owned() } else { format!("{root}{SEPARATOR}") };
    path.len() > root.len() && path.is_char_boundary(root.len()) && super::native::same_path(&path[..root.len()], &root)
}

#[cfg(any(target_os = "macos", windows))]
pub fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<_> = text.split('\n').collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// The files in folder whose names start with prefix and end with suffix, sorted.
pub fn files(folder: &str, prefix: &str, suffix: &str) -> Vec<String> {
    let mut found: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.len() >= prefix.len() + suffix.len() && n.starts_with(prefix) && n.ends_with(suffix))
        .map(|n| join(folder, &n))
        .collect();
    found.sort();
    found
}

pub fn exists(path: &str) -> bool {
    Path::new(path).exists()
}

/// Nothing is at path, not even a broken link.
pub fn gone(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

/// A missing file is what the caller wanted.
pub fn unless_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Deletes a file or link, or a folder and everything in it, without
/// following links.
pub fn remove_all(path: &str) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(info) if info.is_dir() => unless_missing(fs_err::remove_dir_all(path)),
        Ok(_) => unless_missing(fs_err::remove_file(path)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Makes one folder, which may already exist, with mode where modes exist.
pub fn make_dir(path: &str, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    let result = {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(mode).create(path)
    };
    #[cfg(windows)]
    let result = {
        let _ = mode;
        std::fs::create_dir(path)
    };
    match result {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(io::Error::new(e.kind(), format!("could not create {path}: {e}"))),
        _ => Ok(()),
    }
}

/// Sets permission bits where the system has them.
pub fn set_mode(path: &str, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    return fs_err::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode));
    #[cfg(windows)]
    {
        let _ = (path, mode);
        Ok(())
    }
}
