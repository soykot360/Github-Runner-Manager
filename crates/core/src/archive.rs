//! Reads tar.gz and zip archives member by member, and creates their files
//! inside one folder that nothing can lead out of.
use anyhow::{Result, bail};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, DirBuilder, OpenOptions};
use flate2::read::MultiGzDecoder;
use std::fs::File;
use std::io::{self, BufReader, ErrorKind, Read};
use std::path::Path;
use tar::EntryType;

pub enum Kind {
    Dir,
    File,
    Symlink(String),
    Hardlink(String),
    /// Describes the archive itself.
    Metadata,
    Other,
}

pub struct Member {
    pub name: String,
    pub kind: Kind,
    pub mode: u32,
    pub size: u64,
    /// Windows calls a file that leads elsewhere a reparse point.
    pub reparse: bool,
}

pub type Visit<'a> = dyn FnMut(Member, &mut dyn Read) -> Result<()> + 'a;

fn text(bytes: &[u8]) -> Result<String> {
    match std::str::from_utf8(bytes) {
        Ok(name) => Ok(name.into()),
        Err(_) => bail!("unsafe archive path {:?}", String::from_utf8_lossy(bytes)),
    }
}

pub fn read_tar_gz(archive: &Path, visit: &mut Visit) -> Result<()> {
    let mut archive = tar::Archive::new(MultiGzDecoder::new(BufReader::new(File::open(archive)?)));
    for entry in archive.entries()? {
        let mut entry = entry?;
        let link = entry.link_name_bytes().map(|l| text(&l)).transpose()?.unwrap_or_default();
        let kind = match entry.header().entry_type() {
            EntryType::Directory => Kind::Dir,
            EntryType::Regular | EntryType::Continuous => Kind::File,
            EntryType::Symlink => Kind::Symlink(link),
            EntryType::Link => Kind::Hardlink(link),
            EntryType::XGlobalHeader => Kind::Metadata,
            _ => Kind::Other,
        };
        let member = Member { name: text(&entry.path_bytes())?, kind, mode: entry.header().mode()?, size: entry.size(), reparse: false };
        visit(member, &mut entry)?;
    }
    Ok(())
}

pub fn read_zip(archive: &Path, visit: &mut Visit) -> Result<()> {
    let mut archive = zip::ZipArchive::new(BufReader::new(File::open(archive)?))?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = text(entry.name_raw())?;
        let mode = entry.unix_mode().unwrap_or(0);
        let mut link = String::new();
        let kind = match mode & 0o170_000 {
            _ if name.ends_with('/') => Kind::Dir,
            0o040_000 => Kind::Dir,
            0 | 0o100_000 => Kind::File,
            0o120_000 => {
                entry.by_ref().take(4096).read_to_string(&mut link)?;
                Kind::Symlink(link)
            }
            _ => Kind::Other,
        };
        let member = Member { name, kind, mode, size: entry.size(), reparse: entry.external_attributes() & 0x400 != 0 };
        visit(member, &mut entry)?;
    }
    Ok(())
}

/// A slash-separated path that stays below its folder on every system.
pub fn safe_path(name: &str) -> bool {
    !name.contains(['\\', ':', '\0']) && name.split('/').all(|part| !matches!(part, "" | "." | "..") && !(cfg!(windows) && reserved(part)))
}

/// Windows opens a device for these names, and drops a final dot or space.
fn reserved(part: &str) -> bool {
    let base = part.split('.').next().unwrap_or(part).trim_end().to_ascii_uppercase();
    let numbered = base.strip_prefix("COM").or_else(|| base.strip_prefix("LPT"));
    part.ends_with(['.', ' '])
        || matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || numbered.is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
}

/// A new folder being filled. No path or link it is given can reach outside it.
pub struct Tree {
    root: Dir,
    dir_mode: u32,
}

impl Tree {
    /// Creates dest, which must not exist.
    pub fn create(dest: &Path, dir_mode: u32) -> Result<Tree> {
        #[cfg_attr(windows, allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, dir_mode);
        builder.create(dest)?;
        Ok(Tree { root: Dir::open_ambient_dir(dest, ambient_authority())?, dir_mode })
    }

    pub fn dirs(&self, path: &Path) -> Result<()> {
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        cap_std::fs::DirBuilderExt::mode(&mut builder, self.dir_mode);
        #[cfg(not(unix))]
        let _ = (&mut builder, self.dir_mode);
        let mut missing: Vec<&Path> = path.ancestors().filter(|p| !p.as_os_str().is_empty()).collect();
        while let Some(dir) = missing.pop() {
            match self.root.create_dir_with(dir, &builder) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists && self.root.metadata(dir)?.is_dir() => {}
                result => result?,
            }
        }
        Ok(())
    }

    /// Creates a new file of exactly size bytes and reports whether the member had them.
    pub fn file(&self, path: &Path, mode: u32, data: &mut dyn Read, size: u64) -> Result<bool> {
        self.dirs(path.parent().unwrap_or(Path::new("")))?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        cap_std::fs::OpenOptionsExt::mode(&mut options, mode);
        #[cfg(not(unix))]
        let _ = mode;
        let mut file = self.root.open_with(path, &options)?;
        Ok(io::copy(&mut data.take(size + 1), &mut file)? == size)
    }

    pub fn symlink(&self, target: &str, path: &Path) -> Result<()> {
        self.dirs(path.parent().unwrap_or(Path::new("")))?;
        #[cfg(unix)]
        self.root.symlink(target, path)?;
        #[cfg(windows)]
        self.root.symlink_file(target, path)?;
        Ok(())
    }

    pub fn hardlink(&self, target: &Path, path: &Path) -> Result<()> {
        Ok(self.root.hard_link(target, &self.root, path)?)
    }

    /// A regular file, not a link to one; executable by its owner where the system records that.
    pub fn has_program(&self, path: &str, executable: bool) -> bool {
        let Ok(info) = self.root.symlink_metadata(path) else { return false };
        #[cfg(unix)]
        if executable && cap_std::fs::PermissionsExt::mode(&info.permissions()) & 0o100 == 0 {
            return false;
        }
        #[cfg(not(unix))]
        let _ = executable;
        info.is_file()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use std::path::PathBuf;

    pub struct Item<'a>(pub &'a str, pub EntryType, pub &'a str);

    /// Writes names as they are, also those a careful archiver refuses. The
    /// third field is the link target, or the content of a file.
    pub fn tar_gz(dir: &Path, items: &[Item]) -> PathBuf {
        let path = dir.join("test.tar.gz");
        let mut builder = tar::Builder::new(GzEncoder::new(File::create(&path).unwrap(), flate2::Compression::fast()));
        for Item(name, kind, text) in items {
            let mut header = tar::Header::new_gnu();
            header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
            header.set_entry_type(*kind);
            header.set_mode(0o777);
            let body = if *kind == EntryType::Regular { text.as_bytes() } else { b"" };
            if matches!(kind, EntryType::Symlink | EntryType::Link) {
                header.as_mut_bytes()[157..157 + text.len()].copy_from_slice(text.as_bytes());
            }
            header.set_size(body.len() as u64);
            header.set_cksum();
            builder.append(&header, body).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap();
        path
    }

    #[test]
    fn paths() {
        for good in ["a", "a/b.txt", "bin/Runner.Listener", "..a/b"] {
            assert!(safe_path(good), "{good}");
        }
        for bad in ["", ".", "..", "/a", "a/", "a//b", "a/../b", "a\\b", "c:d", "a\0"] {
            assert!(!safe_path(bad), "{bad:?}");
        }
        assert!(reserved("nul") && reserved("COM1.txt") && reserved("a.") && !reserved("console") && !reserved("com10"));
    }

    /// Each link alone looks harmless; together they lead out of the folder.
    #[cfg(unix)]
    #[test]
    fn chained_links_cannot_leave_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        let tree = Tree::create(&dir.path().join("out"), 0o755).unwrap();
        tree.symlink("..", Path::new("a/up")).unwrap();
        let _ = tree.symlink("../..", Path::new("a/up/far"));
        assert!(tree.file(Path::new("far/escaped"), 0o644, &mut &b"x"[..], 1).is_err());
        assert!(tree.file(Path::new("a/up/far/escaped"), 0o644, &mut &b"x"[..], 1).is_err());
        assert!(!dir.path().join("escaped").exists() && !dir.path().parent().unwrap().join("escaped").exists());
    }
}
